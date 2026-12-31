//! Reads the text of a copied image with the recognition built into Windows: nothing leaves the PC.

/// The size to read an image at: Windows refuses a side longer than `max`.
fn fit(w: u32, h: u32, max: u32) -> (u32, u32) {
    let side = w.max(h);
    if side <= max {
        return (w, h);
    }
    let scale = |n: u32| ((n as u64 * max as u64 / side as u64) as u32).max(1);
    (scale(w), scale(h))
}

#[cfg(windows)]
pub use win::{Failure, read};

#[cfg(windows)]
mod win {
    use super::fit;
    use std::sync::Arc;
    use windows::Graphics::Imaging::*;
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::Streams::{DataWriter, InMemoryRandomAccessStream};
    use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
    use windows::core::Error;

    #[derive(Debug)]
    pub enum Failure {
        /// Windows has no text recognition for any of the user's languages.
        NoLanguage,
        /// Mostly a damaged image.
        Windows(Error),
    }

    impl From<Error> for Failure {
        fn from(e: Error) -> Failure {
            Failure::Windows(e)
        }
    }

    /// `image` is the content of a `Content::Image`. `done` runs once, on a thread that then ends.
    /// An image without text gives an empty string.
    pub fn read(image: Arc<Vec<u8>>, done: impl FnOnce(Result<String, Failure>) + Send + 'static) {
        std::thread::spawn(move || done(recognize(&image)));
    }

    fn recognize(image: &[u8]) -> Result<String, Failure> {
        unsafe { RoInitialize(RO_INIT_MULTITHREADED)? };
        let engine = OcrEngine::TryCreateFromUserProfileLanguages().map_err(|e| {
            // Windows reports a missing language as a success without an engine.
            if e.code().is_ok() {
                Failure::NoLanguage
            } else {
                Failure::Windows(e)
            }
        })?;

        let stream = InMemoryRandomAccessStream::new()?;
        let writer = DataWriter::CreateDataWriter(&stream.GetOutputStreamAt(0)?)?;
        writer.WriteBytes(image)?;
        writer.StoreAsync()?.join()?;
        let decoder = BitmapDecoder::CreateAsync(&stream)?.join()?;
        let (w, h) = fit(
            decoder.PixelWidth()?,
            decoder.PixelHeight()?,
            OcrEngine::MaxImageDimension()?,
        );
        let transform = BitmapTransform::new()?;
        transform.SetScaledWidth(w)?;
        transform.SetScaledHeight(h)?;
        transform.SetInterpolationMode(BitmapInterpolationMode::Fant)?;
        // shortcut: transparent areas are read as black, so black text on them is missed; blend
        // the pixels on white if such copies turn out to be common.
        let bitmap = decoder
            .GetSoftwareBitmapTransformedAsync(
                BitmapPixelFormat::Bgra8,
                BitmapAlphaMode::Premultiplied,
                &transform,
                ExifOrientationMode::RespectExifOrientation,
                ColorManagementMode::DoNotColorManage,
            )?
            .join()?;

        let mut lines = Vec::new();
        for line in engine.RecognizeAsync(&bitmap)?.join()?.Lines()? {
            lines.push(line.Text()?.to_string_lossy());
        }
        // The line ending that every Windows app accepts in a paste.
        Ok(lines.join("\r\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::fit;

    #[test]
    fn large_images_are_scaled_down() {
        assert_eq!(fit(1920, 1080, 10000), (1920, 1080));
        assert_eq!(fit(10000, 10000, 10000), (10000, 10000));
        assert_eq!(fit(20000, 5000, 10000), (10000, 2500));
        assert_eq!(fit(3, 40000, 10000), (1, 10000));
        assert_eq!(fit(u32::MAX, u32::MAX, 10000), (10000, 10000));
    }
}
