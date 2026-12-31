//! The letters and the pictures of every window: Geist and Geist Mono (OFL), and a part of Lucide
//! (ISC). They come with the program, so that it looks the same on every version of Windows.

use std::sync::OnceLock;
use windows::Win32::Graphics::DirectWrite::*;
use windows::core::*;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Font {
    #[default]
    Text,
    /// Every sign has the same width: small capitals over a section, times, sizes.
    Mono,
    /// Texts from `icons`.
    Icon,
}

const FILES: [&[u8]; 6] = [
    include_bytes!("../assets/fonts/Geist-Regular.ttf"),
    include_bytes!("../assets/fonts/Geist-Medium.ttf"),
    include_bytes!("../assets/fonts/Geist-SemiBold.ttf"),
    include_bytes!("../assets/fonts/GeistMono-Regular.ttf"),
    include_bytes!("../assets/fonts/GeistMono-Medium.ttf"),
    include_bytes!("../assets/fonts/icons.ttf"),
];

struct Shared(IDWriteFontCollection);
// SAFETY: made by the shared factory, whose objects can be used from any thread.
unsafe impl Send for Shared {}
unsafe impl Sync for Shared {}

fn load() -> Result<IDWriteFontCollection> {
    unsafe {
        let write: IDWriteFactory5 = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
        let loader = write.CreateInMemoryFontFileLoader()?;
        write.RegisterFontFileLoader(&loader)?;
        let set = write.CreateFontSetBuilder()?;
        for file in FILES {
            let size = file.len() as u32;
            let data = file.as_ptr().cast();
            let file = loader.CreateInMemoryFontFileReference(&write, data, size, None)?;
            set.AddFontFile(&file)?;
        }
        let fonts = write.CreateFontCollectionFromFontSet(&set.CreateFontSet()?)?;
        fonts.cast()
    }
}

/// `None` where they cannot be read: Windows then shows its own letters.
fn collection() -> Option<&'static IDWriteFontCollection> {
    static FONTS: OnceLock<Option<Shared>> = OnceLock::new();
    let fonts = FONTS.get_or_init(|| {
        load()
            .inspect_err(|e| crate::log(&format!("fonts: {e}")))
            .ok()
            .map(Shared)
    });
    fonts.as_ref().map(|f| &f.0)
}

/// `weight`: 400, 500 or 600.
pub fn format(
    write: &IDWriteFactory,
    font: Font,
    weight: DWRITE_FONT_WEIGHT,
    size: f32,
) -> Result<IDWriteTextFormat> {
    let fonts = collection();
    let family = match font {
        _ if fonts.is_none() => w!("Segoe UI Variable Text"),
        Font::Text => w!("Geist"),
        Font::Mono => w!("Geist Mono"),
        Font::Icon => w!("lucide"),
    };
    unsafe {
        write.CreateTextFormat(
            family,
            fonts,
            weight,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size,
            w!(""),
        )
    }
}
