//! Camera preview in a small panel, like a mirror. No picture is kept or saved.
//!
//! The camera is open only while the panel is, and is let go before the panel disappears.
// shortcut: the "N" editions of Windows lack Media Foundation, and the whole app then fails to
// start; look its functions up while running if someone has one

/// What to ask of a camera: large enough for the panel, smooth, and no more than that.
/// Each mode is a width, a height and frames per second.
fn best_mode(modes: &[(u32, u32, f32)]) -> Option<usize> {
    let rank = |&(w, h, fps): &(u32, u32, f32)| {
        let area = u64::from(w) * u64::from(h);
        let size = if w >= 640 { area } else { u64::MAX - area };
        (w < 640, fps < 24.0, size)
    };
    (0..modes.len())
        .filter(|&i| modes[i].0 > 0 && modes[i].1 > 0)
        .min_by_key(|&i| rank(&modes[i]))
}

/// Largest place for a `w` by `h` picture in the box, centered.
fn fit(w: f32, h: f32, max_w: f32, max_h: f32) -> (f32, f32, f32, f32) {
    let scale = (max_w / w).min(max_h / h);
    let (w, h) = (w * scale, h * scale);
    ((max_w - w) / 2.0, (max_h - h) / 2.0, w, h)
}

/// Copies rows from memory whose first row may be the last one, as `pitch` below zero tells.
/// `None` when `data` is too short for it.
fn rows(data: &[u8], pitch: i32, row: usize, count: usize) -> Option<Vec<u8>> {
    let step = pitch.unsigned_abs() as usize;
    if row == 0 || count == 0 || step < row || data.len() < step.checked_mul(count - 1)? + row {
        return None;
    }
    let mut out = Vec::with_capacity(row * count);
    for i in 0..count {
        let line = if pitch < 0 { count - 1 - i } else { i };
        out.extend_from_slice(&data[line * step..][..row]);
    }
    Some(out)
}

#[cfg(windows)]
pub use win::Camera;

#[cfg(windows)]
mod win {
    use super::*;
    use crate::logic::Rect;
    use crate::panel::{self, Align, Canvas, Input, Options, Panel, Text, Waker, color};
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
    use std::sync::mpsc::{Receiver, Sender, channel};
    use std::sync::{Arc, Mutex};
    use windows::Win32::Foundation::E_FAIL;
    use windows::Win32::Graphics::Direct2D::Common::*;
    use windows::Win32::Graphics::Direct2D::*;
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
    use windows::Win32::Media::MediaFoundation::*;
    use windows::Win32::System::Com::*;
    use windows::core::{HRESULT, Ref, Result, implement};
    use windows_numerics::Matrix3x2;

    /// Panel, in the units of `Canvas`.
    const W: f32 = 336.0;
    const H: f32 = 236.0;
    const BAR: f32 = 36.0;
    const EDGE: f32 = 8.0;
    /// No real camera goes above; a false size must not take all the memory.
    const MAX_SIDE: u32 = 8192;

    #[derive(Default)]
    struct Shared {
        /// The panel is open.
        open: AtomicBool,
        close: AtomicBool,
        pictures: AtomicU32,
        /// Known once the thread is ready.
        waker: Mutex<Option<Waker>>,
    }

    /// The panel closes when this is dropped, or when the user closes it.
    pub struct Camera(Arc<Shared>);

    impl Camera {
        /// Shows the default camera with its corner at this pixel of the desktop.
        pub fn open(x: i32, y: i32, french: bool) -> Camera {
            let shared = Arc::new(Shared::default());
            shared.open.store(true, Relaxed);
            let theirs = shared.clone();
            std::thread::spawn(move || {
                if let Err(e) = run(&theirs, x, y, french) {
                    crate::log(&format!("camera panel: {e}"));
                }
                // Its number may be given to another thread from now on.
                *theirs.waker.lock().unwrap() = None;
                theirs.open.store(false, Relaxed);
            });
            Camera(shared)
        }

        /// False once the user closed the panel.
        pub fn is_open(&self) -> bool {
            self.0.open.load(Relaxed)
        }

        /// For the probe.
        pub fn report(&self) -> String {
            let pictures = self.0.pictures.load(Relaxed);
            format!("open {}, {pictures} pictures", self.is_open())
        }
    }

    impl Drop for Camera {
        fn drop(&mut self) {
            self.0.close.store(true, Relaxed);
            if let Some(waker) = *self.0.waker.lock().unwrap() {
                waker.wake();
            }
        }
    }

    struct Picture(IMFSample);

    // SAFETY: Media Foundation samples can be used from any thread.
    unsafe impl Send for Picture {}

    type Sample = std::result::Result<Option<Picture>, HRESULT>;

    /// Runs on a Media Foundation thread: it only passes the picture on.
    #[implement(IMFSourceReaderCallback)]
    struct Callback(Sender<Sample>, Waker);

    impl IMFSourceReaderCallback_Impl for Callback_Impl {
        fn OnReadSample(
            &self,
            status: HRESULT,
            _: u32,
            flags: u32,
            _: i64,
            sample: Ref<IMFSample>,
        ) -> Result<()> {
            let ended = MF_SOURCE_READERF_ERROR.0 | MF_SOURCE_READERF_ENDOFSTREAM.0;
            let _ = self.0.send(if status.is_err() {
                Err(status)
            } else if flags & ended as u32 != 0 {
                Err(E_FAIL)
            } else {
                Ok(sample.cloned().map(Picture))
            });
            self.1.wake();
            Ok(())
        }
        fn OnFlush(&self, _: u32) -> Result<()> {
            Ok(())
        }
        fn OnEvent(&self, _: u32, _: Ref<IMFMediaEvent>) -> Result<()> {
            Ok(())
        }
    }

    const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

    /// The camera light is on as long as this lives.
    struct Source {
        device: IMFActivate,
        media: IMFMediaSource,
        reader: Option<IMFSourceReader>,
        samples: Receiver<Sample>,
        w: u32,
        h: u32,
        pitch: i32,
    }

    /// `Ok(None)`: this PC has no camera.
    fn open(waker: Waker) -> Result<Option<Source>> {
        unsafe {
            let mut wanted = None;
            MFCreateAttributes(&mut wanted, 1)?;
            let Some(wanted) = wanted else {
                return Ok(None);
            };
            wanted.SetGUID(
                &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
                &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
            )?;
            let (mut list, mut count) = (std::ptr::null_mut(), 0);
            MFEnumDeviceSources(&wanted, &mut list, &mut count)?;
            // Takes every one out of the list, to free them all.
            let found: Vec<_> = (0..count as usize)
                .filter_map(|i| list.add(i).read())
                .collect();
            CoTaskMemFree(Some(list as *const _));
            // shortcut: the first camera, add a choice once someone has two
            let Some(device) = found.into_iter().next() else {
                return Ok(None);
            };
            let media: IMFMediaSource = device.ActivateObject()?;
            let (tx, samples) = channel();
            // From here on, any error lets go of the camera.
            let mut source = Source {
                device,
                media,
                reader: None,
                samples,
                w: 0,
                h: 0,
                pitch: 0,
            };
            let mut options = None;
            MFCreateAttributes(&mut options, 2)?;
            let Some(options) = options else {
                return Ok(None);
            };
            options.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)?;
            let callback: IMFSourceReaderCallback = Callback(tx, waker).into();
            options.SetUnknown(&MF_SOURCE_READER_ASYNC_CALLBACK, &callback)?;
            let reader = MFCreateSourceReaderFromMediaSource(&source.media, &options)?;
            let reader = source.reader.insert(reader);

            let modes: Vec<_> = (0..500)
                .map_while(|i| reader.GetNativeMediaType(VIDEO, i).ok())
                .collect();
            let sizes: Vec<_> = modes
                .iter()
                .map(|m| {
                    let (w, h) = halves(m.GetUINT64(&MF_MT_FRAME_SIZE).unwrap_or(0));
                    let (n, d) = halves(m.GetUINT64(&MF_MT_FRAME_RATE).unwrap_or(0));
                    (w, h, n as f32 / d.max(1) as f32)
                })
                .collect();
            let output = MFCreateMediaType()?;
            output.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            output.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
            if let Some(i) = best_mode(&sizes) {
                reader.SetCurrentMediaType(VIDEO, None, &modes[i])?;
                let size = modes[i].GetUINT64(&MF_MT_FRAME_SIZE)?;
                output.SetUINT64(&MF_MT_FRAME_SIZE, size)?;
            }
            reader.SetCurrentMediaType(VIDEO, None, &output)?;
            source.format()?;
            source.ask()?;
            Ok(Some(source))
        }
    }

    fn halves(n: u64) -> (u32, u32) {
        ((n >> 32) as u32, n as u32)
    }

    impl Source {
        fn format(&mut self) -> Result<()> {
            let Some(reader) = &self.reader else {
                return Err(E_FAIL.into());
            };
            unsafe {
                let now = reader.GetCurrentMediaType(VIDEO)?;
                (self.w, self.h) = halves(now.GetUINT64(&MF_MT_FRAME_SIZE)?);
                if !(1..=MAX_SIDE).contains(&self.w) || !(1..=MAX_SIDE).contains(&self.h) {
                    return Err(E_FAIL.into());
                }
                // Stored as unsigned, though it is below zero for a picture kept upside down.
                self.pitch = now
                    .GetUINT32(&MF_MT_DEFAULT_STRIDE)
                    .map_or(self.w as i32 * 4, |p| p as i32);
            }
            Ok(())
        }

        /// The answer comes through the callback.
        fn ask(&self) -> Result<()> {
            match &self.reader {
                Some(r) => unsafe { r.ReadSample(VIDEO, 0, None, None, None, None) },
                None => Err(E_FAIL.into()),
            }
        }

        fn pixels(&self, sample: &IMFSample) -> Result<Vec<u8>> {
            unsafe {
                let buffer = sample.ConvertToContiguousBuffer()?;
                let (mut data, mut len) = (std::ptr::null_mut(), 0);
                buffer.Lock(&mut data, None, Some(&mut len))?;
                let data = std::slice::from_raw_parts(data, len as usize);
                let copy = rows(data, self.pitch, self.w as usize * 4, self.h as usize);
                buffer.Unlock()?;
                copy.ok_or_else(|| E_FAIL.into())
            }
        }
    }

    impl Drop for Source {
        fn drop(&mut self) {
            self.reader = None;
            unsafe {
                let _ = self.media.Shutdown();
                let _ = self.device.ShutdownObject();
            }
        }
    }

    fn run(shared: &Shared, x: i32, y: i32, french: bool) -> Result<()> {
        // Fails only if the thread already has COM, and this thread is ours.
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let waker = Waker::here();
        *shared.waker.lock().unwrap() = Some(waker);
        // Out of screenshots and recordings.
        let mut p = Panel::new(Options {
            private: true,
            ..Default::default()
        })?;
        p.place(x, y, W, H)?;
        let say = |fr, en| if french { fr } else { en };
        let title = say("Aperçu caméra", "Camera preview");
        let mut note = say("Ouverture de la caméra…", "Opening the camera…");
        let blocked = say(
            "Caméra bloquée ou déjà utilisée par une autre app",
            "Camera blocked, or in use by another app",
        );
        p.draw(|c| paint(c, title, note, None))?;

        unsafe { MFStartup(MF_VERSION, MFSTARTUP_LITE)? };
        // Before the first picture, the camera may take seconds: a close waits for that.
        let mut source = match open(waker) {
            Ok(Some(source)) => Some(source),
            Ok(None) => {
                note = say("Aucune caméra trouvée", "No camera found");
                None
            }
            Err(e) => {
                crate::log(&format!("camera: {e}"));
                note = blocked;
                None
            }
        };
        let mut result = p.draw(|c| paint(c, title, note, None));
        while result.is_ok() && !shared.close.load(Relaxed) {
            let Some(events) = panel::wait(None) else {
                break;
            };
            let over = events.iter().any(|(_, input)| match input {
                Input::Up(x, y) => *x > W - BAR && *y < BAR,
                Input::Close => true,
                _ => false,
            });
            if over {
                break;
            }
            if events.iter().any(|(_, input)| *input == Input::Screen) {
                result = p.draw(|c| paint(c, title, note, None));
            }
            let Some(s) = &mut source else { continue };
            let Some(sample) = s.samples.try_iter().last() else {
                continue;
            };
            // A camera sends empty readings while it starts: ask again.
            let shown = sample.map_err(Into::into).and_then(|sample| {
                if let Some(Picture(sample)) = sample {
                    s.format()?;
                    let pixels = s.pixels(&sample)?;
                    let (w, h) = (s.w, s.h);
                    result = p.draw(|c| paint(c, title, "", Some((&pixels, w, h))));
                    shared.pictures.fetch_add(1, Relaxed);
                }
                s.ask()
            });
            if let Err(e) = shown {
                crate::log(&format!("camera stopped: {e}"));
                source = None;
                note = blocked;
                result = p.draw(|c| paint(c, title, note, None));
            }
        }
        // The camera goes before the panel: its light is never on without a preview.
        drop(source);
        let _ = unsafe { MFShutdown() };
        result
    }

    fn paint(c: &Canvas, title: &str, note: &str, picture: Option<(&[u8], u32, u32)>) {
        let area = |x, y, w, h| Rect { x, y, w, h };
        c.fill(area(0.0, 0.0, c.w, c.h), 20.0, color(0x000000, 0.94));
        let bold = Text {
            bold: true,
            ..Default::default()
        };
        c.text(title, area(16.0, 0.0, c.w - BAR - 16.0, BAR), &bold);
        let (x, y, r) = (c.w - BAR / 2.0 - 2.0, BAR / 2.0, 4.5);
        let gray = color(0xffffff, 0.7);
        c.line((x - r, y - r), (x + r, y + r), 1.6, gray);
        c.line((x - r, y + r), (x + r, y - r), 1.6, gray);
        let (w, h) = (c.w - 2.0 * EDGE, c.h - BAR - EDGE - 4.0);
        let Some((pixels, pw, ph)) = picture else {
            let centered = Text {
                align: Align::Center,
                color: gray,
                ..Default::default()
            };
            return c.text(note, area(EDGE, BAR, w, h), &centered);
        };
        let properties = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        let size = D2D_SIZE_U {
            width: pw,
            height: ph,
        };
        // SAFETY: `pixels` holds `ph` rows of `pw` pixels of 4 bytes, as `rows` made it.
        let bitmap = unsafe {
            let data = Some(pixels.as_ptr().cast());
            c.target.CreateBitmap(size, data, pw * 4, &properties)
        };
        if let Ok(bitmap) = bitmap {
            let (x, y, w, h) = fit(pw as f32, ph as f32, w, h);
            // Left and right swapped, as in a mirror.
            let mirror = Matrix3x2 {
                m11: -1.0,
                m12: 0.0,
                m21: 0.0,
                m22: 1.0,
                m31: c.w,
                m32: 0.0,
            };
            unsafe { c.target.SetTransform(&mirror) };
            c.picture(&bitmap, area(EDGE + x, BAR + y, w, h), 1.0);
            unsafe { c.target.SetTransform(&Matrix3x2::identity()) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_smallest_smooth_mode_that_fills_the_panel() {
        let modes = [
            (1920, 1080, 30.0),
            (640, 480, 30.0),
            (640, 480, 5.0),
            (320, 240, 60.0),
        ];
        assert_eq!(best_mode(&modes), Some(1));
        assert_eq!(best_mode(&modes[..1]), Some(0));
        assert_eq!(best_mode(&[(640, 480, 5.0), (1280, 720, 30.0)]), Some(1));
        assert_eq!(best_mode(&[(160, 120, 30.0), (320, 240, 30.0)]), Some(1));
        assert_eq!(best_mode(&[(0, 0, 30.0)]), None);
        assert_eq!(best_mode(&[]), None);
    }

    #[test]
    fn pictures_keep_their_shape() {
        assert_eq!(fit(640.0, 480.0, 320.0, 180.0), (40.0, 0.0, 240.0, 180.0));
        assert_eq!(fit(1280.0, 720.0, 320.0, 200.0), (0.0, 10.0, 320.0, 180.0));
    }

    #[test]
    fn rows_are_put_in_order() {
        let data = [1, 1, 9, 2, 2, 9, 3, 3];
        assert_eq!(rows(&data, 3, 2, 3).unwrap(), [1, 1, 2, 2, 3, 3]);
        assert_eq!(rows(&data, -3, 2, 3).unwrap(), [3, 3, 2, 2, 1, 1]);
        assert_eq!(rows(&data, 3, 2, 4), None, "too short");
        assert_eq!(rows(&data, 1, 2, 2), None, "rows would overlap");
        assert_eq!(rows(&data, i32::MIN, 2, 3), None);
        assert_eq!(rows(&[], 4, 4, 0), None);
    }
}
