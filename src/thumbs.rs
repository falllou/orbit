//! Small pictures for the lines of the lists: copied images and icons of apps. Made on their own
//! thread, since a copied image can take a tenth of a second to decode.

/// Largest preview, in pixels.
const MAX: (u32, u32) = (240, 160);
#[cfg(windows)]
const ICON: i32 = 64;
/// More than a tab shows at once. With 150 KB each at most, 3.6 MB in all.
#[cfg(windows)]
const KEPT: usize = 24;
/// Far above any screen: a small file may claim any size.
const MAX_PIXELS: u64 = 200_000_000;

/// Four bytes a pixel, premultiplied, blue first.
pub struct Thumb {
    pub w: u32,
    pub h: u32,
    pub pixels: Vec<u8>,
}

/// The size of a preview: never larger than the image. `None` for an unreasonable one.
fn fit(w: u32, h: u32) -> Option<(u32, u32)> {
    if w == 0 || h == 0 || w as u64 * h as u64 > MAX_PIXELS {
        return None;
    }
    let k = (MAX.0 as f64 / w as f64)
        .min(MAX.1 as f64 / h as f64)
        .min(1.0);
    let scale = |n: u32| ((n as f64 * k).round() as u32).max(1);
    Some((scale(w), scale(h)))
}

#[cfg(windows)]
pub use win::{Source, Thumbs};

#[cfg(windows)]
mod win {
    use super::*;
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};
    use std::sync::mpsc::{Sender, channel};
    use std::sync::{Arc, Mutex};
    use windows::Win32::Foundation::E_INVALIDARG;
    use windows::Win32::Graphics::Imaging::*;
    use windows::Win32::System::Com::*;
    use windows::core::Result;

    pub enum Source {
        /// An encoded image.
        Image(Arc<Vec<u8>>),
        /// The icon of an app, by its app user model id.
        App(String),
        /// The icon of what the shell calls so.
        Icon(PathBuf),
        /// What is in a file, or its icon.
        File(PathBuf),
    }

    /// By key. `None` while it is made, or when it cannot be.
    type Ready = HashMap<u64, Option<Arc<Thumb>>>;

    pub struct Thumbs {
        ready: Arc<Mutex<Ready>>,
        tx: Sender<(u64, Source)>,
    }

    impl Thumbs {
        /// `notify` runs on the thread of the previews when one is ready.
        pub fn start(notify: impl Fn() + Send + 'static) -> Thumbs {
            let (tx, rx) = channel::<(u64, Source)>();
            let ready = Arc::new(Mutex::new(Ready::new()));
            let shared = ready.clone();
            std::thread::spawn(move || {
                // The shell gives its icons to such a thread only.
                let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
                for (key, source) in rx {
                    // Without a picture, the line keeps its text.
                    if let Ok(thumb) = make(&source) {
                        shared.lock().unwrap().insert(key, Some(Arc::new(thumb)));
                        notify();
                    }
                }
            });
            Thumbs { ready, tx }
        }

        /// Never waits: the first call for a key asks for it.
        pub fn get(&self, key: u64, source: impl FnOnce() -> Source) -> Option<Arc<Thumb>> {
            let mut ready = self.ready.lock().unwrap();
            if let Some(known) = ready.get(&key) {
                return known.clone();
            }
            if ready.len() >= KEPT {
                // What is on the screen is asked for again.
                ready.clear();
            }
            ready.insert(key, None);
            let _ = self.tx.send((key, source()));
            None
        }
    }

    fn make(source: &Source) -> Result<Thumb> {
        match source {
            Source::Image(bytes) => decode(bytes),
            Source::App(id) => icon(Path::new(&format!(r"shell:AppsFolder\{id}"))),
            Source::Icon(name) => icon(name),
            // A type without previews gives a large icon there: it would look like a picture.
            Source::File(path) => preview(path).or_else(|_| icon(path)),
        }
    }

    fn icon(name: &Path) -> Result<Thumb> {
        decode(&crate::picture::of_item(name, ICON, true)?)
    }

    fn preview(path: &Path) -> Result<Thumb> {
        decode(&crate::picture::preview(path, MAX.0 as i32)?)
    }

    fn decode(bytes: &[u8]) -> Result<Thumb> {
        unsafe {
            let wic: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let stream = wic.CreateStream()?;
            stream.InitializeFromMemory(bytes)?;
            let decoder = wic.CreateDecoderFromStream(
                &stream,
                std::ptr::null(),
                WICDecodeMetadataCacheOnDemand,
            )?;
            let frame = decoder.GetFrame(0)?;
            let (mut w, mut h) = (0, 0);
            frame.GetSize(&mut w, &mut h)?;
            let (w, h) = fit(w, h).ok_or(E_INVALIDARG)?;
            let scaler = wic.CreateBitmapScaler()?;
            scaler.Initialize(&frame, w, h, WICBitmapInterpolationModeFant)?;
            let small = WICConvertBitmapSource(&GUID_WICPixelFormat32bppPBGRA, &scaler)?;
            let mut pixels = vec![0; (w * h * 4) as usize];
            small.CopyPixels(std::ptr::null(), w * 4, &mut pixels)?;
            Ok(Thumb { w, h, pixels })
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn a_copied_image_gets_small_and_a_broken_one_is_refused() {
            let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            let png = crate::picture::screen_png(1920, 1080, &[200; 1920 * 1080 * 4]).unwrap();
            let t = decode(&png).unwrap();
            assert_eq!((t.w, t.h), (240, 135));
            assert_eq!(&t.pixels[..4], [200, 200, 200, 255]);
            assert!(decode(b"not an image").is_err());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fit;

    #[test]
    fn previews_keep_their_shape_and_stay_small() {
        assert_eq!(fit(1920, 1080), Some((240, 135)));
        assert_eq!(fit(16, 16), Some((16, 16)));
        assert_eq!(fit(10_000, 10), Some((240, 1)));
        assert_eq!(fit(1, 10_000), Some((1, 160)));
        assert_eq!(fit(0, 5), None);
        assert_eq!(fit(u32::MAX, u32::MAX), None);
    }
}
