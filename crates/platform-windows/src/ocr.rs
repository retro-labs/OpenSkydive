// SPDX-License-Identifier: GPL-3.0-only

//! On-device text recognition with the WinRT OCR engine.

use openskydive_core::Failure;
use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapDecoder, BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::{DataWriter, InMemoryRandomAccessStream};

use crate::{com, uia};

const NO_LANGUAGE: &str = "系统未安装文字识别语言包";

/// Prefers Simplified Chinese when its recognizer is installed, otherwise the user's languages.
fn engine() -> Option<OcrEngine> {
    let chinese = OcrEngine::AvailableRecognizerLanguages().ok().and_then(|languages| {
        languages.into_iter().find(|language| {
            language
                .LanguageTag()
                .is_ok_and(|tag| tag.to_string().to_ascii_lowercase().starts_with("zh-hans"))
        })
    });
    chinese
        .and_then(|language| OcrEngine::TryCreateFromLanguage(&language).ok())
        .or_else(|| OcrEngine::TryCreateFromUserProfileLanguages().ok())
}

fn decode(jpeg: &[u8]) -> windows::core::Result<SoftwareBitmap> {
    let stream = InMemoryRandomAccessStream::new()?;
    let writer = DataWriter::CreateDataWriter(&stream)?;
    writer.WriteBytes(jpeg)?;
    writer.StoreAsync()?.join()?;
    // Detaching keeps the stream open for the decoder when the writer goes away.
    writer.DetachStream()?;
    stream.Seek(0)?;
    BitmapDecoder::CreateAsync(&stream)?
        .join()?
        .GetSoftwareBitmapConvertedAsync(BitmapPixelFormat::Bgra8, BitmapAlphaMode::Premultiplied)?
        .join()
}

pub fn recognize(jpeg: &[u8]) -> Result<String, Failure> {
    com::init();
    let failed = |error: windows::core::Error| Failure(format!("文字识别失败（{}）", uia::hex(&error)));
    let engine = engine().ok_or_else(|| Failure::from(NO_LANGUAGE))?;
    let bitmap = decode(jpeg).map_err(failed)?;
    let result = engine.RecognizeAsync(&bitmap).map_err(failed)?.join().map_err(failed)?;
    let mut lines = Vec::new();
    for line in &result.Lines().map_err(failed)? {
        lines.push(line.Text().map_err(failed)?.to_string());
    }
    Ok(lines.join("\n"))
}
