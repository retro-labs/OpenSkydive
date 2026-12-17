// SPDX-License-Identifier: GPL-3.0-only

//! A native callback can replace only one waiting image. The actor owns all policy,
//! including freshness, switching displays, and fallback to snapshot capture.
use super::{EDGE, Msg, Workspace};
use openskydive_core::Failure;
use openskydive_platform::{Frame, Screen, VideoStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::time::{Instant, timeout};

type Sample = (Instant, Result<Frame, Failure>);

pub(super) struct Video {
    pub screen: Screen,
    tag: u64,
    latest: Arc<Mutex<Option<Sample>>>,
    stream: Option<VideoStream>,
}

impl Workspace {
    pub(super) fn start_video(&mut self, screen: Screen) {
        let tag = self.tag();
        let Some(call) = &mut self.call else { return };
        let latest = Arc::new(Mutex::new(None::<Sample>));
        call.video = Some(Video {
            screen,
            tag,
            latest: latest.clone(),
            stream: None,
        });
        call.metrics.counters.streaming = false;
        let tx = self.tx.clone();
        let open = self.platform.pointer.stream(
            screen,
            EDGE,
            Arc::new(move |result| {
                let mut slot = latest.lock().unwrap();
                if slot.as_ref().is_some_and(|(_, result)| result.is_err()) {
                    return;
                }
                if slot.replace((Instant::now(), result)).is_none()
                    && let Some(tx) = tx.upgrade()
                {
                    let _ = tx.send(Msg::VideoFrame(tag));
                }
            }),
        );
        self.spawn(async move {
            let stream = timeout(Duration::from_secs(3), open).await.ok().and_then(Result::ok);
            Msg::VideoReady(tag, stream)
        });
    }

    pub(in crate::workspace) fn video_ready(&mut self, tag: u64, stream: Option<VideoStream>) {
        let Some(c) = &mut self.call else { return };
        let Some(video) = c.video.as_mut().filter(|v| v.tag == tag) else {
            return;
        };
        video.stream = stream;
        if video.stream.is_none() {
            video.tag = 0;
        }
    }

    pub(in crate::workspace) fn video_frame(&mut self, tag: u64) {
        let Some(c) = &mut self.call else { return };
        let Some(video) = c.video.as_mut().filter(|v| v.tag == tag) else {
            return;
        };
        let Some((at, frame)) = video.latest.lock().unwrap().take() else {
            return;
        };
        let Ok(frame) = frame else {
            video.tag = 0;
            video.stream = None;
            c.metrics.counters.streaming = false;
            return;
        };
        if !c.sees
            || c.seen != Some(frame.screen)
            || self.platform.pointer.screen() != Ok(frame.screen)
            || c.looking.is_some()
            || self.performing.is_some()
            || c.last_look.is_some_and(|since| since >= at)
            || at.elapsed() > Duration::from_millis(500)
        {
            return;
        }
        c.metrics.counters.streaming = true;
        c.metrics.counters.video_frames += 1;
        self.capture_frame(None, Some(frame));
    }
}
