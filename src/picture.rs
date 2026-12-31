//! Pictures as PNG files in memory, which `Panel::load` and the island read. Needs COM.

use std::path::Path;
use windows::Win32::Foundation::{E_OUTOFMEMORY, E_POINTER, SIZE};
use windows::Win32::Graphics::Gdi::{DeleteObject, HPALETTE};
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::HICON;
use windows::core::{GUID, HSTRING, Result};

fn wic() -> Result<IWICImagingFactory> {
    unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
}

/// `pixels` are rows of blue, green, red and one ignored byte, top first.
pub fn screen_png(w: u32, h: u32, pixels: &[u8]) -> Result<Vec<u8>> {
    let format = &GUID_WICPixelFormat32bppBGR;
    let bitmap = unsafe { wic()?.CreateBitmapFromMemory(w, h, format, w * 4, pixels)? };
    encode(&bitmap, &GUID_WICPixelFormat24bppBGR)
}

/// The icon or the preview Explorer shows, at most `side` pixels wide and high. Slow for a video.
/// `name` is a path, or any name the shell understands.
pub fn of_item(name: &Path, side: i32, icon: bool) -> Result<Vec<u8>> {
    of_shell(
        name,
        side,
        if icon {
            SIIGBF_ICONONLY
        } else {
            SIIGBF_RESIZETOFIT
        },
    )
}

/// What is in a file, as Explorer shows it. Fails for a type without previews.
pub fn preview(name: &Path, side: i32) -> Result<Vec<u8>> {
    of_shell(name, side, SIIGBF_THUMBNAILONLY)
}

/// The icon of a window or of a program.
pub fn of_icon(icon: HICON) -> Result<Vec<u8>> {
    let bitmap = unsafe { wic()?.CreateBitmapFromHICON(icon)? };
    encode(&bitmap, &GUID_WICPixelFormat32bppBGRA)
}

fn of_shell(name: &Path, side: i32, flags: SIIGBF) -> Result<Vec<u8>> {
    unsafe {
        let item: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(name), None)?;
        let handle = item.GetImage(SIZE { cx: side, cy: side }, flags)?;
        let wic = wic()?;
        let read = |alpha| wic.CreateBitmapFromHBITMAP(handle, HPALETTE::default(), alpha);
        let bitmap = (|| -> Result<_> {
            let bitmap = read(WICBitmapUsePremultipliedAlpha)?;
            // Some old handlers leave the alpha empty: the picture is opaque then.
            Ok(if blank(&bitmap)? {
                read(WICBitmapIgnoreAlpha)?
            } else {
                bitmap
            })
        })();
        let _ = DeleteObject(handle.into());
        encode(&bitmap?, &GUID_WICPixelFormat32bppBGRA)
    }
}

fn blank(bitmap: &IWICBitmap) -> Result<bool> {
    let (mut w, mut h) = (0, 0);
    unsafe {
        let pixels = WICConvertBitmapSource(&GUID_WICPixelFormat32bppPBGRA, bitmap)?;
        pixels.GetSize(&mut w, &mut h)?;
        let mut rows = vec![0; w as usize * h as usize * 4];
        pixels.CopyPixels(std::ptr::null(), w * 4, &mut rows)?;
        Ok(rows.iter().skip(3).step_by(4).all(|a| *a == 0))
    }
}

fn encode(bitmap: &IWICBitmap, format: &GUID) -> Result<Vec<u8>> {
    unsafe {
        let stream = SHCreateMemStream(None).ok_or(E_OUTOFMEMORY)?;
        let encoder = wic()?.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let mut frame = None;
        encoder.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
        let frame = frame.ok_or(E_POINTER)?;
        frame.Initialize(None)?;
        let pixels = WICConvertBitmapSource(format, bitmap)?;
        frame.WriteSource(&pixels, std::ptr::null())?;
        frame.Commit()?;
        encoder.Commit()?;
        let mut size = 0;
        stream.Seek(0, STREAM_SEEK_END, Some(&mut size))?;
        stream.Seek(0, STREAM_SEEK_SET, None)?;
        let mut png = vec![0; size as usize];
        let mut read = 0;
        stream
            .Read(png.as_mut_ptr() as _, size as u32, Some(&mut read))
            .ok()?;
        png.truncate(read as usize);
        Ok(png)
    }
}
