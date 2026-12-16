// SPDX-License-Identifier: GPL-3.0-only

//! Screen region to JPEG: GDI copies the pixels, the WinRT imaging encoder compresses them.

use openskydive_core::Failure;
use openskydive_platform::BoxFuture;
use windows::Foundation::PropertyType;
use windows::Foundation::PropertyValue;
use windows::Graphics::Imaging::{
    BitmapAlphaMode, BitmapEncoder, BitmapPixelFormat, BitmapPropertySet, BitmapTypedValue,
};
use windows::Storage::Streams::{DataReader, InMemoryRandomAccessStream};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
    DeleteDC, DeleteObject, GetDC, HBITMAP, HDC, HGDIOBJ, ReleaseDC, SRCCOPY, SelectObject,
};
use windows::core::HSTRING;

use crate::{com, oneshot, uia};

const ENCODING_FAILED: &str = "截图编码失败";

/// Starts copying and encoding `region` (virtual-screen pixels) on a dedicated thread.
pub fn capture(region: RECT) -> BoxFuture<'static, Result<Vec<u8>, Failure>> {
    let (sender, receiver) = oneshot::channel();
    let spawned = std::thread::Builder::new()
        .name("openskydive-capture".into())
        .spawn(move || {
            com::init();
            sender.send(jpeg(region));
        });
    Box::pin(async move {
        spawned.map_err(|error| Failure(format!("无法启动截图线程：{error}")))?;
        receiver.await.unwrap_or_else(|| Err(Failure::from(ENCODING_FAILED)))
    })
}

struct ScreenDc(HDC);

impl Drop for ScreenDc {
    fn drop(&mut self) {
        // SAFETY: releases the DC obtained from `GetDC(None)` on this thread.
        unsafe { ReleaseDC(None, self.0) };
    }
}

struct MemoryDc(HDC);

impl Drop for MemoryDc {
    fn drop(&mut self) {
        // SAFETY: deletes the DC created by `CreateCompatibleDC`; nothing is selected into it any more.
        let _ = unsafe { DeleteDC(self.0) };
    }
}

struct Bitmap(HBITMAP);

impl Drop for Bitmap {
    fn drop(&mut self) {
        // SAFETY: deletes the DIB section created here after it was deselected from its DC.
        let _ = unsafe { DeleteObject(HGDIOBJ(self.0.0)) };
    }
}

/// Keeps a bitmap selected into a DC and restores the previous object when dropped.
struct Selection {
    dc: HDC,
    previous: HGDIOBJ,
}

impl Drop for Selection {
    fn drop(&mut self) {
        // SAFETY: re-selects the object that was in the DC before this selection.
        unsafe { SelectObject(self.dc, self.previous) };
    }
}

fn jpeg(region: RECT) -> Result<Vec<u8>, Failure> {
    let (width, height) = (region.right - region.left, region.bottom - region.top);
    if width <= 0 || height <= 0 {
        return Err(Failure::from("截图区域为空"));
    }
    let blit_failed = |error: windows::core::Error| Failure(format!("截取屏幕失败（{}）", uia::hex(&error)));

    // SAFETY: a null window handle selects the whole virtual screen.
    let screen = ScreenDc(unsafe { GetDC(None) });
    if screen.0.is_invalid() {
        return Err(Failure::from("截取屏幕失败"));
    }
    // SAFETY: `screen.0` is a live screen DC.
    let memory = MemoryDc(unsafe { CreateCompatibleDC(Some(screen.0)) });
    if memory.0.is_invalid() {
        return Err(Failure::from("截取屏幕失败"));
    }
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            // A negative height makes the rows top-down, which is the order the encoder expects.
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits = std::ptr::null_mut();
    // SAFETY: `info` describes a plain 32-bit RGB DIB and `bits` receives the section's pixel pointer.
    let section =
        unsafe { CreateDIBSection(Some(screen.0), &info, DIB_RGB_COLORS, &mut bits, None, 0) }.map_err(blit_failed)?;
    let bitmap = Bitmap(section);
    // SAFETY: both handles are live and the bitmap is not selected into another DC.
    let previous = unsafe { SelectObject(memory.0, HGDIOBJ(bitmap.0.0)) };
    let _selected = Selection { dc: memory.0, previous };
    // SAFETY: destination and source DCs are live; the DIB section holds `width` x `height` pixels.
    unsafe {
        BitBlt(
            memory.0,
            0,
            0,
            width,
            height,
            Some(screen.0),
            region.left,
            region.top,
            SRCCOPY | CAPTUREBLT,
        )
    }
    .map_err(blit_failed)?;

    let len = width as usize * height as usize * 4;
    // SAFETY: the section is `len` bytes, stays alive until `bitmap` drops after this function's
    // last use of the slice, and the blit above finished writing it.
    let pixels = unsafe { std::slice::from_raw_parts(bits.cast::<u8>(), len) };
    encode(pixels, width as u32, height as u32).map_err(|_| Failure::from(ENCODING_FAILED))
}

fn encode(pixels: &[u8], width: u32, height: u32) -> windows::core::Result<Vec<u8>> {
    let stream = InMemoryRandomAccessStream::new()?;
    let options = BitmapPropertySet::new()?;
    let quality = BitmapTypedValue::Create(&PropertyValue::CreateSingle(0.8)?, PropertyType::Single)?;
    options.Insert(&HSTRING::from("ImageQuality"), &quality)?;
    let encoder =
        BitmapEncoder::CreateWithEncodingOptionsAsync(BitmapEncoder::JpegEncoderId()?, &stream, &options)?.join()?;
    // The DIB has no meaningful alpha channel: GDI leaves it at zero.
    encoder.SetPixelData(
        BitmapPixelFormat::Bgra8,
        BitmapAlphaMode::Ignore,
        width,
        height,
        96.0,
        96.0,
        pixels,
    )?;
    encoder.FlushAsync()?.join()?;

    let size =
        u32::try_from(stream.Size()?).map_err(|_| windows::core::Error::from(windows::Win32::Foundation::E_FAIL))?;
    let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0)?)?;
    reader.LoadAsync(size)?.join()?;
    let mut bytes = vec![0; size as usize];
    reader.ReadBytes(&mut bytes)?;
    Ok(bytes)
}
