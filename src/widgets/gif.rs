//! An animated GIF, one picture at a time: only the last one shown is kept.

/// The pictures of a GIF are drawn one over the other here. A large one is made smaller at once.
pub struct Sheet {
    /// Size of the GIF.
    whole: (u32, u32),
    /// One pixel is kept out of this many, in each direction.
    step: u32,
    pub w: u32,
    pub h: u32,
    /// Blue, green, red and alpha, which is all or nothing in a GIF.
    pub pixels: Vec<u32>,
}

/// Where one of its pictures goes, in pixels of the GIF.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Place {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl Sheet {
    /// `side`: the most pixels to keep in each direction.
    pub fn new(w: u32, h: u32, side: u32) -> Sheet {
        let step = w.max(h).div_ceil(side).max(1);
        let (small_w, small_h) = (w.div_ceil(step), h.div_ceil(step));
        Sheet {
            whole: (w, h),
            step,
            w: small_w,
            h: small_h,
            pixels: vec![0; small_w as usize * small_h as usize],
        }
    }

    /// Changes each pixel in `place` to what `color` says for its column and row there.
    fn each(&mut self, place: Place, color: impl Fn(usize, usize) -> Option<u32>) {
        let step = self.step as usize;
        let (x, y) = (place.x as usize, place.y as usize);
        // To the end of the GIF: a picture may go past it.
        let right = (x + place.w as usize).min(self.whole.0 as usize);
        let bottom = (y + place.h as usize).min(self.whole.1 as usize);
        for row in y.div_ceil(step)..bottom.div_ceil(step) {
            for column in x.div_ceil(step)..right.div_ceil(step) {
                if let Some(color) = color(column * step - x, row * step - y)
                    && let Some(pixel) = self.pixels.get_mut(row * self.w as usize + column)
                {
                    *pixel = color;
                }
            }
        }
    }

    pub fn clear(&mut self, place: Place) {
        self.each(place, |_, _| Some(0));
    }

    /// `indexes` are rows of numbers of `colors`. What is clear lets see what was there.
    pub fn draw(&mut self, place: Place, indexes: &[u8], colors: &[u32]) {
        self.each(place, |x, y| {
            let index = *indexes.get(y * place.w as usize + x)?;
            colors.get(index as usize).copied().filter(|c| c >> 24 != 0)
        });
    }
}

#[cfg(windows)]
pub use win::*;

#[cfg(windows)]
mod win {
    use super::super::Picture;
    use super::{Place, Sheet};
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::time::Duration;
    use windows::Win32::Foundation::{E_INVALIDARG, GENERIC_READ};
    use windows::Win32::Graphics::Imaging::*;
    use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
    use windows::core::{HSTRING, PCWSTR, Result, w};

    const MAX_FILE: u64 = 64 << 20;
    /// Of one picture, that Windows decodes at once with one byte for each.
    const MAX_PIXELS: u64 = 4 << 20;
    /// A GIF that never changes.
    const STILL: Duration = Duration::from_secs(86_400);

    /// A file to play. Opened at the first picture asked for.
    pub struct Gif {
        path: PathBuf,
        /// The most pixels to keep in each direction.
        side: u32,
        /// The least time a picture stays, in hundredths of a second.
        least: u32,
        player: Option<Player>,
    }

    struct Player {
        factory: IWICImagingFactory,
        decoder: IWICBitmapDecoder,
        count: u32,
        next: u32,
        sheet: Sheet,
        /// What to do of the last picture before the next one.
        leave: Leave,
    }

    enum Leave {
        Keep,
        Clear(Place),
        Restore(Vec<u32>),
    }

    // SAFETY: the objects of WIC accept calls from any thread, and are used by one at a time, for a
    // `Gif` is only changed through `&mut`.
    unsafe impl Send for Player {}

    impl Gif {
        /// In a `bar`, all of which is drawn again each time, a picture is smaller and stays longer.
        pub fn new(path: &str, bar: bool) -> Gif {
            let (side, least) = if bar { (160, 10) } else { (640, 5) };
            Gif {
                path: path.into(),
                side,
                least,
                player: None,
            }
        }

        /// The next picture, and how long it stays. Starts again after the last one.
        pub fn next(&mut self) -> Result<(Arc<Picture>, Duration)> {
            let mut player = match self.player.take() {
                Some(player) => player,
                None => Player::open(&self.path, self.side)?,
            };
            let mut stay = player.advance()?;
            // A faster GIF keeps its speed, with fewer pictures.
            while player.count > 1 && stay < self.least {
                stay += player.advance()?;
            }
            let picture = Arc::new(Picture {
                w: player.sheet.w,
                h: player.sheet.h,
                pixels: (player.sheet.pixels.iter())
                    .flat_map(|p| p.to_le_bytes())
                    .collect(),
            });
            if player.count == 1 {
                return Ok((picture, STILL));
            }
            self.player = Some(player);
            Ok((picture, Duration::from_millis(stay as u64 * 10)))
        }
    }

    fn number(reader: &IWICMetadataQueryReader, name: PCWSTR) -> Option<u32> {
        let mut value = PROPVARIANT::default();
        unsafe { reader.GetMetadataByName(name, &mut value) }.ok()?;
        u16::try_from(&value).ok().map(u32::from)
    }

    impl Player {
        fn open(path: &Path, side: u32) -> Result<Player> {
            if std::fs::metadata(path)?.len() > MAX_FILE {
                return Err(E_INVALIDARG.into());
            }
            unsafe {
                let factory: IWICImagingFactory =
                    CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
                let cache = WICDecodeMetadataCacheOnDemand;
                let file = HSTRING::from(path);
                let decoder =
                    factory.CreateDecoderFromFilename(&file, None, GENERIC_READ, cache)?;
                let count = decoder.GetFrameCount()?;
                if decoder.GetContainerFormat()? != GUID_ContainerFormatGif || count == 0 {
                    return Err(E_INVALIDARG.into());
                }
                let reader = decoder.GetMetadataQueryReader()?;
                let size = |name| number(&reader, name).unwrap_or(0);
                let (mut w, mut h) = (
                    size(w!("/logscrdesc/Width")),
                    size(w!("/logscrdesc/Height")),
                );
                if w == 0 || h == 0 {
                    decoder.GetFrame(0)?.GetSize(&mut w, &mut h)?;
                }
                if w == 0 || h == 0 {
                    return Err(E_INVALIDARG.into());
                }
                Ok(Player {
                    factory,
                    decoder,
                    count,
                    next: 0,
                    sheet: Sheet::new(w, h, side),
                    leave: Leave::Keep,
                })
            }
        }

        /// Draws the next picture on the sheet. Gives its time in hundredths of a second.
        fn advance(&mut self) -> Result<u32> {
            match std::mem::replace(&mut self.leave, Leave::Keep) {
                Leave::Keep => {}
                Leave::Clear(place) => self.sheet.clear(place),
                Leave::Restore(pixels) => self.sheet.pixels = pixels,
            }
            if self.next == 0 {
                self.sheet.pixels.fill(0);
            }
            let (place, indexes, colors, disposal, delay) = unsafe {
                let frame = self.decoder.GetFrame(self.next)?;
                let mut place = Place::default();
                frame.GetSize(&mut place.w, &mut place.h)?;
                if place.w as u64 * place.h as u64 > MAX_PIXELS
                    || frame.GetPixelFormat()? != GUID_WICPixelFormat8bppIndexed
                {
                    return Err(E_INVALIDARG.into());
                }
                let reader = frame.GetMetadataQueryReader()?;
                let read = |name| number(&reader, name).unwrap_or(0);
                (place.x, place.y) = (read(w!("/imgdesc/Left")), read(w!("/imgdesc/Top")));
                let palette = self.factory.CreatePalette()?;
                frame.CopyPalette(&palette)?;
                let (mut colors, mut count) = ([0; 256], 0);
                palette.GetColors(&mut colors, &mut count)?;
                let mut indexes = vec![0; place.w as usize * place.h as usize];
                frame.CopyPixels(std::ptr::null(), place.w, &mut indexes)?;
                let (disposal, delay) = (w!("/grctlext/Disposal"), w!("/grctlext/Delay"));
                (place, indexes, colors, read(disposal), read(delay))
            };
            self.leave = match disposal {
                2 => Leave::Clear(place),
                3 => Leave::Restore(self.sheet.pixels.clone()),
                _ => Leave::Keep,
            };
            self.sheet.draw(place, &indexes, &colors);
            self.next = (self.next + 1) % self.count;
            // Browsers take a delay this short for a missing one too.
            Ok(if delay < 2 { 10 } else { delay })
        }
    }

    /// For the probe: a GIF of four pictures with each way to leave one, its delays, and the colors
    /// expected at its two ends.
    pub const SAMPLE: &[u8] = include_bytes!("../../assets/probe.gif");

    /// Whether Windows decodes the sample as expected, twice around.
    pub fn check(path: &Path) -> Result<bool> {
        const RED: [u8; 4] = [0, 0, 255, 255];
        const GREEN: [u8; 4] = [0, 255, 0, 255];
        const BLUE: [u8; 4] = [255, 0, 0, 255];
        const CLEAR: [u8; 4] = [0; 4];
        let expected = [
            (RED, RED, 200),
            (GREEN, RED, 300),
            (RED, BLUE, 400),
            (RED, CLEAR, 500),
        ];
        let mut gif = Gif::new(&path.to_string_lossy(), false);
        for _ in 0..2 {
            for (first, last, stay) in expected {
                let (picture, time) = gif.next()?;
                let ends = (picture.pixels.first_chunk(), picture.pixels.last_chunk());
                if ends != (Some(&first), Some(&last)) || time.as_millis() != stay {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: u32 = 0xffff0000;
    const BLUE: u32 = 0xff0000ff;

    #[test]
    fn pictures_go_over_each_other() {
        let mut sheet = Sheet::new(3, 2, 640);
        let all = Place {
            x: 0,
            y: 0,
            w: 3,
            h: 2,
        };
        sheet.draw(all, &[1; 6], &[0, RED]);
        assert_eq!(sheet.pixels, [RED; 6]);
        let part = Place {
            x: 1,
            y: 1,
            w: 2,
            h: 1,
        };
        // The first one is clear.
        sheet.draw(part, &[0, 1], &[0, BLUE]);
        assert_eq!(sheet.pixels[3..], [RED, RED, BLUE]);
        sheet.clear(part);
        assert_eq!(sheet.pixels[3..], [RED, 0, 0]);
    }

    #[test]
    fn a_large_one_is_made_small() {
        let mut sheet = Sheet::new(5, 3, 3);
        assert_eq!((sheet.w, sheet.h, sheet.step), (3, 2, 2));
        let place = Place {
            x: 1,
            y: 1,
            w: 4,
            h: 2,
        };
        sheet.draw(
            place,
            &[0, 1, 2, 3, 4, 5, 6, 7],
            &[
                RED,
                1 << 24,
                2 << 24,
                3 << 24,
                4 << 24,
                5 << 24,
                6 << 24,
                7 << 24,
            ],
        );
        // Only columns 0, 2, 4 and rows 0, 2 are kept.
        assert_eq!(sheet.pixels, [0, 0, 0, 0, 5 << 24, 7 << 24]);
    }

    #[test]
    fn wrong_places_do_no_harm() {
        let mut sheet = Sheet::new(4, 4, 640);
        let far = Place {
            x: 65_535,
            y: 65_535,
            w: 65_535,
            h: 65_535,
        };
        sheet.draw(far, &[1], &[RED, RED]);
        let past = Place {
            x: 3,
            y: 3,
            w: 9,
            h: 9,
        };
        // Fewer numbers than announced, and one without a color.
        sheet.draw(past, &[9], &[RED]);
        sheet.clear(past);
        assert_eq!(sheet.pixels, [0; 16]);
        assert_eq!(Sheet::new(65_535, 1, 640).w, 637);
    }
}
