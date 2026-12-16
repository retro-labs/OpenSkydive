// SPDX-License-Identifier: GPL-3.0-only

//! The microphone: an AVAudioEngine tap feeding either an on-device SFSpeechRecognizer request
//! (dictation) or the caller directly as 16-bit samples (recording), with a loudness gate
//! for voice activity in both.

use std::panic::AssertUnwindSafe;
use std::ptr::{self, NonNull};
use std::slice;
use std::sync::{Arc, Mutex};

use block2::RcBlock;
use objc2::exception;
use objc2::rc::Retained;
use objc2::runtime::NSObjectProtocol;
use objc2::{AnyThread, msg_send, sel};
use objc2_av_foundation::{AVCaptureDevice, AVMediaTypeAudio};
use objc2_avf_audio::{AVAudioEngine, AVAudioFormat, AVAudioNodeTapBlock, AVAudioPCMBuffer, AVAudioTime};
use objc2_foundation::{NSBundle, NSError, NSLocale, NSString, ns_string};
use objc2_speech::{
    SFSpeechAudioBufferRecognitionRequest, SFSpeechRecognitionResult, SFSpeechRecognitionTask, SFSpeechRecognizer,
    SFSpeechRecognizerAuthorizationStatus,
};
use openskydive_core::Failure;
use openskydive_platform::{BoxFuture, Heard, Resampler, Sink, Sound, Speech, Tap, VoiceGate};

use crate::oneshot::{self, Receiver};
use crate::{describe, lock};

const NO_MICROPHONE: &str = "未检测到可用麦克风，请连接后重试，或直接输入文字";
const NO_BUNDLE: &str = "请启动打包后的应用再使用听写";
const NO_BUNDLE_RECORD: &str = "请启动打包后的应用再使用麦克风";
const NOT_ALLOWED: &str = "需要在系统设置中允许麦克风和语音识别";
const NOT_ALLOWED_RECORD: &str = "需要在系统设置中允许麦克风";
const NO_ON_DEVICE: &str = "此语言的本机听写不可用，请在系统设置中启用听写或切换语言";
const NO_INPUT: &str = "声音输入不可用，请在系统设置中选择麦克风后重试";
const NO_START: &str = "无法启动麦克风，请检查系统声音输入后重试";

pub(crate) struct Dictation;

impl Speech for Dictation {
    fn listen(&self, locale: &str, sink: Sink) -> BoxFuture<'static, Result<Box<dyn Send>, Failure>> {
        let locale = locale.to_owned();
        Box::pin(async move {
            check_microphone()?;
            check_bundle(
                &[
                    ns_string!("NSMicrophoneUsageDescription"),
                    ns_string!("NSSpeechRecognitionUsageDescription"),
                ],
                NO_BUNDLE,
            )?;
            let not_allowed = || Failure::from(NOT_ALLOWED);
            // The system terminates the process if asked while the usage descriptions are missing,
            // which `check_bundle` has ruled out.
            let speech = request_speech_access().await.ok_or_else(not_allowed)?;
            if speech != SFSpeechRecognizerAuthorizationStatus::Authorized {
                return Err(not_allowed());
            }
            if !request_microphone_access().await.unwrap_or(false) {
                return Err(not_allowed());
            }
            Ok(Box::new(Listening(start(&locale, sink)?)) as Box<dyn Send>)
        })
    }

    fn record(&self, rate: u32, tap: Tap) -> BoxFuture<'static, Result<Box<dyn Send>, Failure>> {
        Box::pin(async move {
            check_microphone()?;
            // Only the microphone is asked for, so only its usage text is required.
            check_bundle(&[ns_string!("NSMicrophoneUsageDescription")], NO_BUNDLE_RECORD)?;
            if !request_microphone_access().await.unwrap_or(false) {
                return Err(NOT_ALLOWED_RECORD.into());
            }
            Ok(Box::new(open(rate, tap)?) as Box<dyn Send>)
        })
    }
}

fn has_microphone() -> bool {
    // SAFETY: a constant exported by AVFoundation.
    let Some(audio) = (unsafe { AVMediaTypeAudio }) else {
        return false;
    };
    // SAFETY: plain class and property reads.
    unsafe { AVCaptureDevice::defaultDeviceWithMediaType(audio).is_some_and(|device| device.isConnected()) }
}

fn check_microphone() -> Result<(), Failure> {
    if has_microphone() {
        Ok(())
    } else {
        Err(NO_MICROPHONE.into())
    }
}

/// Speech and microphone prompts abort an application whose Info.plist lacks the usage texts.
fn check_bundle(keys: &[&NSString], missing: &'static str) -> Result<(), Failure> {
    let bundle = NSBundle::mainBundle();
    if keys.iter().all(|key| bundle.objectForInfoDictionaryKey(key).is_some()) {
        Ok(())
    } else {
        Err(missing.into())
    }
}

fn request_speech_access() -> Receiver<SFSpeechRecognizerAuthorizationStatus> {
    let (tx, rx) = oneshot::channel();
    let handler = RcBlock::new(move |status: SFSpeechRecognizerAuthorizationStatus| tx.send(status));
    // SAFETY: the handler matches the documented signature and is copied by the callee.
    unsafe { SFSpeechRecognizer::requestAuthorization(&handler) };
    rx
}

fn request_microphone_access() -> Receiver<bool> {
    let (tx, rx) = oneshot::channel();
    let handler = RcBlock::new(move |granted: objc2::runtime::Bool| tx.send(granted.as_bool()));
    // SAFETY: a constant exported by AVFoundation, and a handler matching the documented signature.
    unsafe {
        if let Some(audio) = AVMediaTypeAudio {
            AVCaptureDevice::requestAccessForMediaType_completionHandler(audio, &handler);
        }
    }
    rx
}

/// Everything that runs while dictating. Owned by the guard and, through the result handler,
/// by the recognition task until the audio is released.
struct Session {
    /// Cleared when dictation ends or the guard is dropped; the lock is held while calling it so
    /// that no call can follow the clearing.
    sink: Mutex<Option<Sink>>,
    audio: Mutex<Option<Audio>>,
    gate: Mutex<VoiceGate>,
}

/// The samples of the first channel and their rate. `None` for a buffer that is not floating
/// point, which the microphone tap does not deliver.
///
/// # Safety
/// The slice borrows the buffer's storage, which must not change while it is in use.
unsafe fn first_channel(buffer: &AVAudioPCMBuffer) -> Option<(&[f32], f64)> {
    // SAFETY: plain property reads. A non-null result points at one pointer per channel, each
    // to at least `frameLength` samples.
    unsafe {
        let channels = buffer.floatChannelData();
        if channels.is_null() {
            return None;
        }
        let samples = slice::from_raw_parts((*channels).as_ptr(), buffer.frameLength() as usize);
        Some((samples, buffer.format().sampleRate()))
    }
}

struct Audio {
    engine: Retained<AVAudioEngine>,
    request: Retained<SFSpeechAudioBufferRecognitionRequest>,
    task: Retained<SFSpeechRecognitionTask>,
    _recognizer: Retained<SFSpeechRecognizer>,
}

// SAFETY: AVAudioEngine, the speech request and the task are thread-safe Objective-C objects that
// Apple's samples stop from a different thread than the one that started them.
unsafe impl Send for Audio {}

/// Removes the microphone tap and stops the engine.
fn stop_engine(engine: &AVAudioEngine) {
    // AVFAudio may raise on a route that vanished; nothing useful can be done about that here.
    let _ = exception::catch(AssertUnwindSafe(|| {
        // SAFETY: plain calls on live objects.
        unsafe {
            engine.inputNode().removeTapOnBus(0);
            engine.stop();
        }
    }));
}

impl Audio {
    fn stop(self) {
        stop_engine(&self.engine);
        // SAFETY: plain calls on live objects.
        unsafe {
            self.request.endAudio();
            self.task.cancel();
        }
    }
}

impl Session {
    /// Called from the microphone tap with each buffer.
    fn sounded(&self, buffer: &AVAudioPCMBuffer) {
        // SAFETY: the engine does not touch the buffer during the tap callback.
        let Some((samples, rate)) = (unsafe { first_channel(buffer) }) else {
            return;
        };
        let change = lock(&self.gate).feed(samples, rate);
        if let (Some(active), Some(callback)) = (change, lock(&self.sink).as_ref()) {
            callback(Heard::Voice(active));
        }
    }

    fn heard(&self, text: Option<String>, last: bool, failure: Option<String>) {
        let mut sink = lock(&self.sink);
        let Some(callback) = sink.as_ref() else {
            return;
        };
        if let Some(text) = text {
            callback(Heard::Text(text));
        }
        if last || failure.is_some() {
            if let Some(callback) = sink.take() {
                callback(Heard::Ended(failure.map(Failure)));
            }
            drop(sink);
            self.release();
        }
    }

    /// Idempotent. Never called with the sink lock held: cancelling may re-enter the result handler.
    fn release(&self) {
        if let Some(audio) = lock(&self.audio).take() {
            audio.stop();
        }
    }
}

struct Listening(Arc<Session>);

impl Drop for Listening {
    fn drop(&mut self) {
        *lock(&self.0.sink) = None;
        self.0.release();
    }
}

fn start(locale: &str, sink: Sink) -> Result<Arc<Session>, Failure> {
    let locale = NSLocale::initWithLocaleIdentifier(NSLocale::alloc(), &NSString::from_str(locale));
    // SAFETY: plain calls on live objects.
    let recognizer = unsafe { SFSpeechRecognizer::initWithLocale(SFSpeechRecognizer::alloc(), &locale) }
        .filter(|recognizer| unsafe { recognizer.isAvailable() && recognizer.supportsOnDeviceRecognition() })
        .ok_or_else(|| Failure::from(NO_ON_DEVICE))?;
    // Permissions and devices can change while the user answers the prompts.
    check_microphone()?;

    // SAFETY: plain construction and setters on objects this function owns.
    let (engine, request) = unsafe {
        let request = SFSpeechAudioBufferRecognitionRequest::new();
        request.setShouldReportPartialResults(true);
        request.setRequiresOnDeviceRecognition(true);
        (AVAudioEngine::new(), request)
    };
    let session = Arc::new(Session {
        sink: Mutex::new(Some(sink)),
        audio: Mutex::new(None),
        gate: Mutex::default(),
    });
    let on_buffer = {
        let request = request.clone();
        let session = Arc::downgrade(&session);
        move |buffer: &AVAudioPCMBuffer| {
            // SAFETY: plain call on live objects.
            unsafe { request.appendAudioPCMBuffer(buffer) };
            if let Some(session) = session.upgrade() {
                session.sounded(buffer);
            }
        }
    };
    start_engine(&engine, on_buffer).map_err(|reason| Failure(format!("听写启动失败，{reason}")))?;
    let handler = {
        let session = session.clone();
        RcBlock::new(move |result: *mut SFSpeechRecognitionResult, error: *mut NSError| {
            // SAFETY: the system passes null or live objects for the duration of the call.
            let (text, last) = unsafe { result.as_ref() }.map_or((None, false), |result| unsafe {
                (
                    Some(result.bestTranscription().formattedString().to_string()),
                    result.isFinal(),
                )
            });
            // SAFETY: as above.
            session.heard(text, last, unsafe { describe(error) });
        })
    };
    // SAFETY: the request and the handler match the documented signature; the task retains both.
    let task = unsafe { recognizer.recognitionTaskWithRequest_resultHandler(&request, &handler) };
    *lock(&session.audio) = Some(Audio {
        engine,
        request,
        task,
        _recognizer: recognizer,
    });
    // A result handler that already ended the session ran before the audio was stored.
    if lock(&session.sink).is_none() {
        session.release();
    }
    Ok(session)
}

/// What a recording does with the microphone while it runs.
struct Open {
    tap: Tap,
    gate: VoiceGate,
    resampler: Resampler,
}

struct Recording {
    /// Cleared when the guard is dropped; the lock is held while calling the tap so that no
    /// call can follow the clearing.
    open: Mutex<Option<Open>>,
}

impl Recording {
    fn new(rate: u32, tap: Tap) -> Self {
        Self {
            open: Mutex::new(Some(Open {
                tap,
                gate: VoiceGate::default(),
                resampler: Resampler::new(rate),
            })),
        }
    }

    /// Called from the microphone tap with each buffer.
    fn sounded(&self, buffer: &AVAudioPCMBuffer) {
        // SAFETY: the engine does not touch the buffer during the tap callback.
        let Some((samples, rate)) = (unsafe { first_channel(buffer) }) else {
            return;
        };
        let mut open = lock(&self.open);
        let Some(open) = open.as_mut() else {
            return;
        };
        if let Some(active) = open.gate.feed(samples, rate) {
            (open.tap)(Sound::Voice(active));
        }
        let mut converted = Vec::new();
        open.resampler.feed(samples, rate, &mut converted);
        if !converted.is_empty() {
            (open.tap)(Sound::Samples(converted));
        }
    }
}

struct Recorder {
    state: Arc<Recording>,
    engine: Retained<AVAudioEngine>,
}

// SAFETY: AVAudioEngine is a thread-safe Objective-C object that Apple's samples stop from a
// different thread than the one that started it.
unsafe impl Send for Recorder {}

impl Drop for Recorder {
    fn drop(&mut self) {
        // First, so that a buffer in flight finishes and none follows. Removing the tap with the
        // lock held could wait for exactly that buffer.
        *lock(&self.state.open) = None;
        stop_engine(&self.engine);
    }
}

fn open(rate: u32, tap: Tap) -> Result<Recorder, Failure> {
    // Permissions and devices can change while the user answers the prompt.
    check_microphone()?;
    // SAFETY: plain construction.
    let engine = unsafe { AVAudioEngine::new() };
    let state = Arc::new(Recording::new(rate, tap));
    let weak = Arc::downgrade(&state);
    let on_buffer = move |buffer: &AVAudioPCMBuffer| {
        if let Some(state) = weak.upgrade() {
            state.sounded(buffer);
        }
    };
    start_engine(&engine, on_buffer).map_err(|reason| Failure(format!("麦克风启动失败，{reason}")))?;
    Ok(Recorder { state, engine })
}

/// Port of `OSDMicrophone startEngine:tap:error:`. AVFAudio can raise exceptions even during setup,
/// so every call runs under `catch` and nothing unwinds into Rust. `on_buffer` gets each buffer
/// the microphone delivers, on the audio thread.
fn start_engine(engine: &AVAudioEngine, on_buffer: impl Fn(&AVAudioPCMBuffer) + 'static) -> Result<(), String> {
    // The engine keeps the tap, and the caller keeps the engine, so the tap only borrows it.
    let tap = RcBlock::new(move |buffer: NonNull<AVAudioPCMBuffer>, _time: NonNull<AVAudioTime>| {
        // SAFETY: the engine passes a live buffer for the duration of the call.
        on_buffer(unsafe { buffer.as_ref() });
    });
    let mut installed = None;
    let mut running = false;
    let outcome = exception::catch(AssertUnwindSafe(|| -> Result<(), String> {
        // SAFETY: plain calls on live objects.
        let node = unsafe { engine.inputNode() };
        // The output bus can report 44.1 kHz stereo even with no input device, so ask the input side.
        // SAFETY: plain calls on live objects.
        let format = unsafe { node.inputFormatForBus(0) };
        // SAFETY: plain property reads.
        let (channels, rate) = unsafe { (format.channelCount(), format.sampleRate()) };
        if channels == 0 || !rate.is_finite() || rate <= 0.0 {
            return Err(NO_INPUT.into());
        }
        let block = RcBlock::as_ptr(&tap) as AVAudioNodeTapBlock;
        // Leave the format unset so AVFAudio follows the current input route.
        let modern = sel!(installTapOnBus:bufferSize:format:error:block:);
        if node.respondsToSelector(modern) {
            let mut error: *mut NSError = ptr::null_mut();
            let no_format: *const AVAudioFormat = ptr::null();
            // SAFETY: the selector exists on this system; arguments follow its documented signature.
            let added: bool = unsafe {
                msg_send![&*node, installTapOnBus: 0usize, bufferSize: 1024u32, format: no_format, error: &raw mut error, block: block]
            };
            if !added {
                // SAFETY: the callee sets `error` to a live object or leaves it null.
                return Err(unsafe { describe(error) }.unwrap_or_else(|| NO_START.into()));
            }
        } else {
            // SAFETY: the block matches `AVAudioNodeTapBlock`, which the node copies.
            unsafe { node.installTapOnBus_bufferSize_format_block(0, 1024, None, block) };
        }
        installed = Some(node.clone());
        // SAFETY: plain calls on live objects.
        unsafe { engine.prepare() };
        // SAFETY: plain call on a live object.
        unsafe { engine.startAndReturnError() }.map_err(|error| error.localizedDescription().to_string())?;
        running = true;
        Ok(())
    }));
    let result = match outcome {
        Ok(result) => result,
        Err(_) => Err(NO_START.into()),
    };
    if let (Some(node), false) = (installed, running) {
        // Same cleanup as the `@finally` of the Objective-C original.
        let _ = exception::catch(AssertUnwindSafe(|| {
            // SAFETY: plain calls on live objects.
            unsafe {
                node.removeTapOnBus(0);
                engine.stop();
            }
        }));
    }
    result
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use objc2::AnyThread;
    use objc2_avf_audio::{AVAudioEngine, AVAudioFormat, AVAudioPCMBuffer};
    use openskydive_platform::{Heard, Sound, Speech};

    use super::{Dictation, Recording, Session, first_channel};
    use crate::capture::testing::block_on;
    use crate::lock;

    /// One microphone-sized buffer of a 220 Hz tone, built by AVFAudio itself.
    fn buffer(level: f32) -> objc2::rc::Retained<AVAudioPCMBuffer> {
        const FRAMES: u32 = 1024;
        // SAFETY: plain construction, then writes within the capacity just requested.
        unsafe {
            let format = AVAudioFormat::initStandardFormatWithSampleRate_channels(AVAudioFormat::alloc(), 48_000.0, 1)
                .expect("a standard format");
            let buffer = AVAudioPCMBuffer::initWithPCMFormat_frameCapacity(AVAudioPCMBuffer::alloc(), &format, FRAMES)
                .expect("a buffer");
            buffer.setFrameLength(FRAMES);
            let samples = std::slice::from_raw_parts_mut((*buffer.floatChannelData()).as_ptr(), FRAMES as usize);
            for (n, sample) in samples.iter_mut().enumerate() {
                *sample = level * (n as f32 * 220.0 * std::f32::consts::TAU / 48_000.0).sin();
            }
            buffer
        }
    }

    #[test]
    fn microphone_buffers_report_when_a_voice_starts_and_stops() {
        let loud = buffer(0.1);
        // SAFETY: nothing else uses the buffer.
        let (samples, rate) = unsafe { first_channel(&loud) }.expect("float samples");
        assert_eq!((samples.len(), rate), (1024, 48_000.0));
        assert!((samples[100] - 0.1 * (100.0 * 220.0 * std::f32::consts::TAU / 48_000.0).sin()).abs() < 1e-6);

        let changes = Arc::new(Mutex::new(Vec::new()));
        let seen = changes.clone();
        let session = Session {
            sink: Mutex::new(Some(Box::new(move |heard| {
                if let Heard::Voice(active) = heard {
                    seen.lock().unwrap().push(active);
                }
            }))),
            audio: Mutex::new(None),
            gate: Mutex::default(),
        };
        let quiet = buffer(0.001);
        for _ in 0..10 {
            session.sounded(&quiet);
        }
        for _ in 0..5 {
            session.sounded(&loud);
        }
        assert_eq!(*changes.lock().unwrap(), [true]);
        for _ in 0..15 {
            session.sounded(&quiet);
        }
        assert_eq!(*changes.lock().unwrap(), [true, false]);
    }

    /// What a recording tap saw, in order.
    #[derive(Debug, PartialEq)]
    enum Event {
        Voice(bool),
        Samples(Vec<i16>),
    }

    fn recording(rate: u32) -> (Recording, Arc<Mutex<Vec<Event>>>) {
        let events = Arc::new(Mutex::new(Vec::new()));
        let seen = events.clone();
        let recording = Recording::new(
            rate,
            Box::new(move |sound| {
                seen.lock().unwrap().push(match sound {
                    Sound::Voice(active) => Event::Voice(active),
                    Sound::Samples(samples) => Event::Samples(samples),
                });
            }),
        );
        (recording, events)
    }

    fn samples(events: &[Event]) -> Vec<i16> {
        events
            .iter()
            .filter_map(|event| match event {
                Event::Samples(samples) => Some(samples.as_slice()),
                Event::Voice(_) => None,
            })
            .flatten()
            .copied()
            .collect()
    }

    #[test]
    fn recorded_buffers_arrive_as_voice_changes_and_samples_at_the_asked_rate() {
        let (recording, events) = recording(16_000);
        let loud = buffer(0.1);
        for _ in 0..20 {
            recording.sounded(&loud);
        }
        let seen = events.lock().unwrap();
        assert_eq!(seen.iter().filter(|event| **event == Event::Voice(true)).count(), 1);
        assert!(!seen.contains(&Event::Voice(false)));
        let converted = samples(&seen);
        // 20 buffers of 1024 frames at 48 kHz are 6826.67 samples at 16 kHz.
        assert!(converted.len().abs_diff(6827) <= 3, "{} samples", converted.len());
        // A 0.1 sine has an RMS of 0.0707 of full scale; averaging three samples barely dents 220 Hz.
        let rms = (converted.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>() / converted.len() as f64).sqrt();
        let expected = 0.1 / 2f64.sqrt() * f64::from(i16::MAX);
        assert!((rms / expected - 1.0).abs() < 0.03, "rms {rms}, expected {expected}");
    }

    #[test]
    fn nothing_reaches_the_tap_once_the_recording_is_closed() {
        let (recording, events) = recording(16_000);
        let loud = buffer(0.1);
        recording.sounded(&loud);
        let before = events.lock().unwrap().len();
        assert!(before > 0);
        *lock(&recording.open) = None;
        for _ in 0..5 {
            recording.sounded(&loud);
        }
        assert_eq!(events.lock().unwrap().len(), before);
    }

    /// Needs microphone permission for the terminal and an Info.plist with
    /// `NSMicrophoneUsageDescription` in the test binary.
    #[test]
    #[ignore = "records from the real microphone"]
    fn the_real_microphone_delivers_about_a_second_of_samples_per_second() {
        use std::time::{Duration, Instant};

        let chunks = Arc::new(Mutex::new(Vec::new()));
        let seen = chunks.clone();
        let tap = Box::new(move |sound| {
            if let Sound::Samples(samples) = sound {
                seen.lock().unwrap().push(samples.len());
            }
        });
        // SAFETY: plain calls on a fresh engine.
        let input = unsafe { AVAudioEngine::new().inputNode().inputFormatForBus(0).sampleRate() };
        let started = Instant::now();
        let recorder = block_on(Dictation.record(16_000, tap)).expect("an open microphone");
        std::thread::sleep(Duration::from_secs(1));
        drop(recorder);
        let chunks = chunks.lock().unwrap();
        let total: usize = chunks.iter().sum();
        eprintln!(
            "input {input} Hz; {total} samples in {:?} as {} chunks: {chunks:?}",
            started.elapsed(),
            chunks.len()
        );
        assert!((12_000..=20_000).contains(&total), "{total} samples");
    }
}
