//! Drawing: a Direct3D pass for the shape and its glass, then Direct2D for the content.

use crate::fonts::{self, Font};
use crate::icons;
use crate::logic::{self, Action, Grid, Hit, Rect, Tab, VIEW_H, VIEW_W};
use crate::look::{Fill, Look, Rgb, rgb};
use crate::media::Track;
use crate::music::{Levels, Style};
use crate::panel::Canvas;
use crate::rest::{self, Shown};
use crate::thumbs::Thumb;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;
use windows::Win32::Foundation::{E_FAIL, HMODULE, HWND, POINT, RECT};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::core::{Error, Interface, PCSTR, Result, s, w};
use windows_numerics::{Matrix3x2, Vector2};

mod card;
mod music;
mod probe;
pub use card::{Card, Labels, Note};
pub use probe::{probe, probe_drawing};

/// Side of the copy of a cover, in pixels.
const COVER: u32 = 256;

#[repr(C)]
#[derive(Clone, Copy)]
struct Params {
    rect: [f32; 4],
    view: [f32; 2],
    radius: f32,
    scale: f32,
    fill: f32,
    notch: f32,
    time: f32,
    rim: f32,
    top: [f32; 4],
    bottom: [f32; 4],
}

/// How a line of a list is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Kind {
    #[default]
    Card,
    /// Part of what the line before it holds.
    Nested,
    /// Says something, without a click.
    Note,
}

/// A picture, with the key it is known by.
pub type Picture = Option<(u64, Arc<Thumb>)>;

#[derive(Default)]
pub struct Row {
    pub kind: Kind,
    pub text: String,
    /// Under the text.
    pub sub: String,
    pub icon: &'static str,
    pub bright: bool,
    /// On, or the one in use.
    pub marked: bool,
    pub pinned: bool,
    /// A bar under the text, 0 to 1.
    pub level: Option<f32>,
    /// Takes the place of the icon, or of the text of a copy.
    pub picture: Picture,
    /// Small, at the end of the line.
    pub aside: String,
    /// A number under it, or the kind of a copy.
    pub badge: String,
    /// Has a list of its own.
    pub holds: bool,
}

/// A text on several lines, under the first line of the list.
pub struct Message {
    pub text: String,
    /// UTF-16 units of it that are the title.
    pub title: usize,
    /// First visible line.
    pub line: usize,
}

/// What the closed island shows for a moment: a volume change, a lock key...
pub struct Flash {
    pub text: String,
    /// Fills a bar, 0 to 1.
    pub level: Option<f32>,
}

pub struct Scene<'a> {
    pub rect: Rect,
    pub radius: f32,
    /// Left edge of the open card.
    pub card_x: f32,
    /// Factor on what the closed island holds.
    pub closed_scale: f32,
    /// 0 closed, 1 open.
    pub progress: f32,
    pub look: Look,
    pub notch: bool,
    pub track: Option<&'a Track>,
    pub music: Style,
    /// What the visualiser shows, while it does.
    pub levels: Option<Levels>,
    pub tab: Tab,
    pub tabs: Vec<(Tab, &'a str)>,
    /// Too small for any content while closed.
    pub handle: bool,
    pub card: Card<'a>,
    pub flash: Option<&'a Flash>,
    /// Colour of the dot that tells a sensor is in use.
    pub sensor: Option<D2D1_COLOR_F>,
    /// Shown closed in place of the track and the time.
    pub status: Option<&'a str>,
    /// The call of an app, a name and its time: shown as the status, with the app.
    pub call: Option<(&'a crate::call_apps::App, &'a str, &'a str)>,
    /// Shown closed when there is no track.
    pub rest: &'a Shown,
}

pub struct Renderer {
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    /// `None` without a graphics card: the processor draws, and cannot read the desktop.
    output: Option<IDXGIOutput1>,
    swap: IDXGISwapChain1,
    rtv: ID3D11RenderTargetView,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    params: ID3D11Buffer,
    sampler: ID3D11SamplerState,
    desk: ID3D11Texture2D,
    desk_view: ID3D11ShaderResourceView,
    duplication: Option<IDXGIOutputDuplication>,
    holding_frame: bool,
    d2d: ID2D1DeviceContext,
    brush: ID2D1SolidColorBrush,
    factory: ID2D1Factory1,
    /// Around an empty place.
    dashes: ID2D1StrokeStyle,
    wic: IWICImagingFactory,
    body: IDWriteTextFormat,
    centered: IDWriteTextFormat,
    write: IDWriteFactory,
    message: IDWriteTextFormat,
    /// Those of the lines on the screen.
    pictures: HashMap<u64, ID2D1Bitmap1>,
    /// What the last picture covered, in pixels. `None` before the first one.
    drawn: Option<RECT>,
    cover: Option<ID2D1BitmapBrush>,
    /// The cover made soft, behind the card.
    backdrop: Option<ID3D11ShaderResourceView>,
    cover_id: u64,
    /// The one that stands out in the cover.
    cover_color: Option<Rgb>,
    origin: POINT,
    size: (u32, u32),
    scale: f32,
    /// Seconds an animated theme has played, and when it last moved.
    phase: f32,
    moved: Instant,
    // Kept alive: releasing them removes the picture from the screen.
    _composition: (
        IDCompositionDevice,
        IDCompositionTarget,
        IDCompositionVisual,
    ),
}

/// The adapter and output that show the primary screen: on a laptop with two graphics chips,
/// only the chip wired to the screen can read the desktop.
/// The screen that shows this pixel, else the main one.
fn output_at(p: POINT) -> Result<(IDXGIAdapter1, IDXGIOutput1)> {
    let mut main = None;
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
        let mut a = 0;
        while let Ok(adapter) = factory.EnumAdapters1(a) {
            let mut o = 0;
            while let Ok(output) = adapter.EnumOutputs(o) {
                let r = output.GetDesc()?.DesktopCoordinates;
                if (r.left..r.right).contains(&p.x) && (r.top..r.bottom).contains(&p.y) {
                    return Ok((adapter, output.cast()?));
                }
                if r.left == 0 && r.top == 0 {
                    main = Some((adapter.clone(), output.cast()?));
                }
                o += 1;
            }
            a += 1;
        }
    }
    if let Some(main) = main {
        return Ok(main);
    }
    Err(Error::new(E_FAIL, "no primary screen"))
}

const ISLAND: &str = include_str!("island.hlsl");

pub fn compile(source: &str, entry: PCSTR, target: PCSTR) -> Result<Vec<u8>> {
    let (mut code, mut errors) = (None, None);
    unsafe {
        let r = D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            None,
            None,
            None,
            entry,
            target,
            0,
            0,
            &mut code,
            Some(&mut errors),
        );
        let bytes = |b: &ID3DBlob| {
            std::slice::from_raw_parts(b.GetBufferPointer().cast::<u8>(), b.GetBufferSize())
                .to_vec()
        };
        if let (Err(_), Some(e)) = (&r, &errors) {
            crate::log(&String::from_utf8_lossy(&bytes(e)));
        }
        r?;
        code.as_ref().map(bytes).ok_or_else(|| E_FAIL.into())
    }
}

fn d2d_color([r, g, b]: Rgb, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r, g, b, a }
}

fn d2d_rect(r: Rect) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.x,
        top: r.y,
        right: r.x + r.w,
        bottom: r.y + r.h,
    }
}

/// How far the curves of a notch go past its sides: `k` in the shader.
const SHOULDER: f32 = 14.0;

impl Renderer {
    /// The driver of a graphics card costs tens of megabytes: only with `card`, for the themes that need it.
    pub fn new(hwnd: HWND, origin: POINT, scale: f32, card: bool) -> Result<Renderer> {
        if !card || std::env::args().any(|a| a == "--software") {
            return Self::with(hwnd, origin, scale, true);
        }
        Self::with(hwnd, origin, scale, false).or_else(|e| {
            crate::log(&format!("no graphics card, the processor draws: {e}"));
            Self::with(hwnd, origin, scale, true)
        })
    }

    /// Gives back what Direct2D and the driver keep for a next picture.
    pub fn trim(&self) {
        unsafe {
            if let Ok(device) = self.d2d.GetDevice() {
                device.ClearResources(0);
            }
            self.ctx.Flush();
            if let Ok(dxgi) = self.device.cast::<IDXGIDevice3>() {
                dxgi.Trim();
            }
        }
    }

    pub fn software(&self) -> bool {
        self.output.is_none()
    }

    fn with(hwnd: HWND, origin: POINT, scale: f32, software: bool) -> Result<Renderer> {
        let size = (
            (VIEW_W * scale).ceil() as u32,
            (VIEW_H * scale).ceil() as u32,
        );
        unsafe {
            let (adapter, output) = if software {
                (None, None)
            } else {
                let (adapter, output) = output_at(origin)?;
                (Some(adapter.cast::<IDXGIAdapter>()?), Some(output))
            };
            // The picture of a screen starts at its own corner.
            let r = match &output {
                Some(o) => o.GetDesc()?.DesktopCoordinates,
                None => RECT::default(),
            };
            let origin = POINT {
                x: origin.x - r.left,
                y: origin.y - r.top,
            };
            let (mut device, mut ctx) = (None, None);
            D3D11CreateDevice(
                adapter.as_ref(),
                if software {
                    D3D_DRIVER_TYPE_WARP
                } else {
                    D3D_DRIVER_TYPE_UNKNOWN
                },
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT
                    | D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS,
                Some(&[D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut ctx),
            )?;
            let (device, ctx) = (device.unwrap(), ctx.unwrap());
            let dxgi: IDXGIDevice1 = device.cast()?;
            dxgi.SetMaximumFrameLatency(1)?;

            let dxgi_factory: IDXGIFactory2 = dxgi.GetAdapter()?.GetParent()?;
            let swap = dxgi_factory.CreateSwapChainForComposition(
                &device,
                &DXGI_SWAP_CHAIN_DESC1 {
                    Width: size.0,
                    Height: size.1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                    BufferCount: 2,
                    Scaling: DXGI_SCALING_STRETCH,
                    SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                    AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                    ..Default::default()
                },
                None,
            )?;
            let back: ID3D11Texture2D = swap.GetBuffer(0)?;
            let mut rtv = None;
            device.CreateRenderTargetView(&back, None, Some(&mut rtv))?;

            let comp: IDCompositionDevice = DCompositionCreateDevice(&dxgi)?;
            let target = comp.CreateTargetForHwnd(hwnd, true)?;
            let visual = comp.CreateVisual()?;
            visual.SetContent(&swap)?;
            target.SetRoot(&visual)?;
            comp.Commit()?;

            let (mut vs, mut ps) = (None, None);
            device.CreateVertexShader(
                &compile(ISLAND, s!("vs"), s!("vs_5_0"))?,
                None,
                Some(&mut vs),
            )?;
            device.CreatePixelShader(
                &compile(ISLAND, s!("ps"), s!("ps_5_0"))?,
                None,
                Some(&mut ps),
            )?;
            let mut params = None;
            device.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: size_of::<Params>() as u32,
                    BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut params),
            )?;
            let mut sampler = None;
            device.CreateSamplerState(
                &D3D11_SAMPLER_DESC {
                    Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
                    AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                    AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                    AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                    MaxLOD: f32::MAX,
                    ..Default::default()
                },
                Some(&mut sampler),
            )?;
            let (mut desk, mut desk_view) = (None, None);
            device.CreateTexture2D(
                &D3D11_TEXTURE2D_DESC {
                    Width: size.0,
                    Height: size.1,
                    MipLevels: 5,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
                    MiscFlags: D3D11_RESOURCE_MISC_GENERATE_MIPS.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut desk),
            )?;
            let desk = desk.unwrap();
            device.CreateShaderResourceView(&desk, None, Some(&mut desk_view))?;

            let factory: ID2D1Factory1 =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dash = D2D1_STROKE_STYLE_PROPERTIES {
                dashStyle: D2D1_DASH_STYLE_CUSTOM,
                ..Default::default()
            };
            let base: &ID2D1Factory = &factory;
            let dashes = base.CreateStrokeStyle(&dash, Some(&[3.0, 3.0]))?;
            let d2d = factory
                .CreateDevice(&dxgi)?
                .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            let surface: IDXGISurface = back.cast()?;
            let bitmap = d2d.CreateBitmapFromDxgiSurface(
                &surface,
                Some(&D2D1_BITMAP_PROPERTIES1 {
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                    },
                    dpiX: 96.0 * scale,
                    dpiY: 96.0 * scale,
                    bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                    ..Default::default()
                }),
            )?;
            d2d.SetTarget(&bitmap);
            d2d.SetDpi(96.0 * scale, 96.0 * scale);
            // ClearType needs an opaque background, which glass is not.
            d2d.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let brush = d2d.CreateSolidColorBrush(&d2d_color([1.0; 3], 1.0), None)?;

            let write: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let font = |size: f32, weight: DWRITE_FONT_WEIGHT| -> Result<IDWriteTextFormat> {
                let f = fonts::format(&write, Font::Text, weight, size)?;
                f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                let dots = write.CreateEllipsisTrimmingSign(&f)?;
                f.SetTrimming(
                    &DWRITE_TRIMMING {
                        granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                        ..Default::default()
                    },
                    &dots,
                )?;
                Ok(f)
            };
            let centered = font(14.0, DWRITE_FONT_WEIGHT_SEMI_BOLD)?;
            centered.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
            let message = font(13.0, DWRITE_FONT_WEIGHT_NORMAL)?;
            message.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP)?;
            message.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR)?;
            let height = logic::MESSAGE_LINE_H;
            message.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, height, height * 0.75)?;

            Ok(Renderer {
                body: font(13.0, DWRITE_FONT_WEIGHT_NORMAL)?,
                centered,
                write,
                message,
                pictures: HashMap::new(),
                drawn: None,
                device,
                ctx,
                output,
                swap,
                rtv: rtv.unwrap(),
                vs: vs.unwrap(),
                ps: ps.unwrap(),
                params: params.unwrap(),
                sampler: sampler.unwrap(),
                desk,
                desk_view: desk_view.unwrap(),
                duplication: None,
                holding_frame: false,
                d2d,
                brush,
                dashes,
                factory,
                wic: CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?,
                cover: None,
                backdrop: None,
                cover_id: 0,
                cover_color: None,
                origin,
                size,
                scale,
                phase: 0.0,
                moved: Instant::now(),
                _composition: (comp, target, visual),
            })
        }
    }

    pub fn capturing(&self) -> bool {
        self.duplication.is_some()
    }

    /// Fails while the desktop cannot be read (lock screen, permission prompt): try again later.
    pub fn start_capture(&mut self) -> Result<()> {
        let output = self.output.as_ref().ok_or(E_FAIL)?;
        self.duplication = Some(unsafe { output.DuplicateOutput(&self.device)? });
        self.holding_frame = false;
        Ok(())
    }

    pub fn stop_capture(&mut self) {
        self.duplication = None;
        self.holding_frame = false;
    }

    /// Takes the newest desktop picture. True when the part behind the view changed.
    pub fn capture(&mut self) -> bool {
        let Some(dup) = self.duplication.clone() else {
            return false;
        };
        unsafe {
            if self.holding_frame {
                let _ = dup.ReleaseFrame();
                self.holding_frame = false;
            }
            let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut frame = None;
            match dup.AcquireNextFrame(0, &mut info, &mut frame) {
                Ok(()) => self.holding_frame = true,
                Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return false,
                Err(_) => {
                    self.stop_capture();
                    return false;
                }
            }
            // Zero means only the pointer moved.
            if info.LastPresentTime == 0 || !self.touched(&dup, &info) {
                return false;
            }
            let Some(Ok(texture)) = frame.map(|f| f.cast::<ID3D11Texture2D>()) else {
                return false;
            };
            // shortcut: assumes an unrotated screen, handle the rotation when a portrait one is used
            let (x, y) = (self.origin.x.max(0) as u32, self.origin.y.max(0) as u32);
            let area = D3D11_BOX {
                left: x,
                top: y,
                front: 0,
                right: x + self.size.0,
                bottom: y + self.size.1,
                back: 1,
            };
            self.ctx
                .CopySubresourceRegion(&self.desk, 0, 0, 0, 0, &texture, 0, Some(&area));
            self.ctx.GenerateMips(&self.desk_view);
        }
        true
    }

    fn touched(&self, dup: &IDXGIOutputDuplication, info: &DXGI_OUTDUPL_FRAME_INFO) -> bool {
        let view = RECT {
            left: self.origin.x,
            top: self.origin.y,
            right: self.origin.x + self.size.0 as i32,
            bottom: self.origin.y + self.size.1 as i32,
        };
        let meets = |r: &RECT| {
            r.left < view.right && r.right > view.left && r.top < view.bottom && r.bottom > view.top
        };
        let bytes = info.TotalMetadataBufferSize as usize;
        if bytes == 0 {
            return true;
        }
        let mut dirty = vec![RECT::default(); bytes / size_of::<RECT>() + 1];
        let mut moved = vec![
            DXGI_OUTDUPL_MOVE_RECT::default();
            bytes / size_of::<DXGI_OUTDUPL_MOVE_RECT>() + 1
        ];
        let (mut d, mut m) = (0, 0);
        unsafe {
            let ok = dup
                .GetFrameMoveRects(size_of_val(&moved[..]) as u32, moved.as_mut_ptr(), &mut m)
                .and_then(|_| {
                    dup.GetFrameDirtyRects(
                        size_of_val(&dirty[..]) as u32,
                        dirty.as_mut_ptr(),
                        &mut d,
                    )
                });
            if ok.is_err() {
                return true;
            }
        }
        dirty[..d as usize / size_of::<RECT>()].iter().any(meets)
            || moved[..m as usize / size_of::<DXGI_OUTDUPL_MOVE_RECT>()]
                .iter()
                .any(|r| meets(&r.DestinationRect))
    }

    fn load_cover(&mut self, track: &Track) -> Result<()> {
        self.cover = None;
        self.backdrop = None;
        self.cover_color = None;
        self.cover_id = track.cover_id;
        if track.cover.is_empty() {
            return Ok(());
        }
        unsafe {
            let stream = self.wic.CreateStream()?;
            stream.InitializeFromMemory(&track.cover)?;
            let decoder = self.wic.CreateDecoderFromStream(
                &stream,
                std::ptr::null(),
                WICDecodeMetadataCacheOnDemand,
            )?;
            // Small copy with good filtering: album art is often 640 px wide.
            let scaler = self.wic.CreateBitmapScaler()?;
            scaler.Initialize(
                &decoder.GetFrame(0)?,
                COVER,
                COVER,
                WICBitmapInterpolationModeFant,
            )?;
            let converter = self.wic.CreateFormatConverter()?;
            converter.Initialize(
                &scaler,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeCustom,
            )?;
            // The pixels must leave `track.cover` before this returns.
            let copy = self
                .wic
                .CreateBitmapFromSource(&converter, WICBitmapCacheOnLoad)?;
            let mut pixels = vec![0; (COVER * COVER * 4) as usize];
            copy.CopyPixels(std::ptr::null(), COVER * 4, &mut pixels)?;
            self.cover_color = crate::music::main_color(&pixels);
            self.backdrop = Some(self.soft(&pixels)?);
            let bitmap = self.d2d.CreateBitmapFromWicBitmap(&copy, None)?;
            self.cover = Some(self.d2d.CreateBitmapBrush(&bitmap, None, None)?.into());
        }
        Ok(())
    }

    fn soft(&self, cover: &[u8]) -> Result<ID3D11ShaderResourceView> {
        const N: u32 = crate::music::BACKDROP as u32;
        let pixels = crate::music::backdrop(cover, COVER as usize);
        let kind = D3D11_TEXTURE2D_DESC {
            Width: N,
            Height: N,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            ..Default::default()
        };
        let data = D3D11_SUBRESOURCE_DATA {
            pSysMem: pixels.as_ptr().cast(),
            SysMemPitch: N * 4,
            ..Default::default()
        };
        let (mut texture, mut view) = (None, None);
        unsafe {
            self.device
                .CreateTexture2D(&kind, Some(&data), Some(&mut texture))?;
            let texture = texture.ok_or(E_FAIL)?;
            self.device
                .CreateShaderResourceView(&texture, None, Some(&mut view))?;
        }
        view.ok_or_else(|| E_FAIL.into())
    }

    fn load_pictures(&mut self, card: &Card) {
        let all = || {
            let rows = card.rows.iter().map(|r| &r.picture);
            let slots = card.slots.iter().flatten().map(|s| &s.1);
            rows.chain(slots).chain([&card.app]).flatten()
        };
        self.pictures.retain(|key, _| all().any(|p| p.0 == *key));
        for (key, t) in all() {
            if self.pictures.contains_key(key) {
                continue;
            }
            let size = D2D_SIZE_U {
                width: t.w,
                height: t.h,
            };
            let kind = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                ..Default::default()
            };
            let pixels = Some(t.pixels.as_ptr().cast());
            // Without it, the line keeps its text.
            if let Ok(b) = unsafe { self.d2d.CreateBitmap(size, pixels, t.w * 4, &kind) } {
                self.pictures.insert(*key, b);
            }
        }
    }

    /// The message laid out, and its number of lines.
    fn layout(&self, text: &str, title: usize) -> Result<(IDWriteTextLayout, usize)> {
        let wide: Vec<u16> = text.encode_utf16().collect();
        let width = logic::message_rect().w - 24.0;
        let mut all = DWRITE_TEXT_METRICS::default();
        unsafe {
            let layout = (self.write).CreateTextLayout(&wide, &self.message, width, f32::MAX)?;
            let title = DWRITE_TEXT_RANGE {
                startPosition: 0,
                length: title as u32,
            };
            if title.length > 0 {
                layout.SetFontWeight(DWRITE_FONT_WEIGHT_SEMI_BOLD, title)?;
            }
            layout.GetMetrics(&mut all)?;
            Ok((layout, all.lineCount as usize))
        }
    }

    /// Lines a message takes.
    pub fn lines(&self, text: &str, title: usize) -> usize {
        self.layout(text, title).map_or(0, |l| l.1)
    }

    pub fn draw(&mut self, scene: &Scene) -> Result<()> {
        if let Some(t) = scene.track
            && t.cover_id != self.cover_id
            && let Err(e) = self.load_cover(t)
        {
            crate::log(&format!("cover: {e}"));
        }
        self.load_pictures(&scene.card);
        let s = self.scale;
        let mut look = scene.look;
        // Until the desktop can be read. The tint alone is between a black and a white window.
        if look.fill == Fill::Glass && !self.capturing() {
            look.fill = Fill::Plain;
        }
        // Closed, the theme waits where it stopped.
        let since = self.moved.elapsed().as_secs_f32().min(0.1);
        self.moved = Instant::now();
        if look.pace().is_some() && scene.progress > 0.0 {
            self.phase += since * look.speed;
        }
        let radius = scene.radius * look.corners;
        // A notch hangs from the edge: its rounded top is pushed out of the screen.
        let above = if scene.notch { radius * 2.0 } else { 0.0 };
        let r = Rect {
            y: scene.rect.y - above,
            h: scene.rect.h + above,
            ..scene.rect
        };
        // Fades out while the card closes.
        let tint = match &self.backdrop {
            Some(_)
                if scene.tab == Tab::Music
                    && scene.track.is_some()
                    && scene.card.pane.is_none() =>
            {
                look.tint() * scene.progress.clamp(0.0, 1.0)
            }
            _ => 0.0,
        };
        // All that the shape can reach, its shoulders included: the processor may be the one drawing.
        let margin = SHOULDER + 2.0;
        let clamp = |v: f32, most: u32| (v * s).clamp(0.0, most as f32) as i32;
        let area = RECT {
            left: clamp(r.x - margin, self.size.0),
            top: clamp(r.y - margin, self.size.1),
            right: clamp(r.x + r.w + margin, self.size.0).max(1),
            bottom: clamp(r.y + r.h + margin, self.size.1).max(1),
        };
        let params = Params {
            rect: [
                (r.x + r.w / 2.0) * s,
                (r.y + r.h / 2.0) * s,
                r.w / 2.0 * s,
                r.h / 2.0 * s,
            ],
            view: [self.size.0 as f32, self.size.1 as f32],
            radius: radius * s,
            scale: s,
            fill: look.fill as u8 as f32,
            notch: scene.notch as u8 as f32,
            time: self.phase,
            rim: look.rim,
            top: [look.top[0], look.top[1], look.top[2], look.mix],
            bottom: [look.bottom[0], look.bottom[1], look.bottom[2], tint],
        };
        unsafe {
            let c = &self.ctx;
            c.UpdateSubresource(&self.params, 0, None, (&raw const params).cast(), 0, 0);
            c.ClearRenderTargetView(&self.rtv, &[0.0; 4]);
            c.OMSetRenderTargets(Some(&[Some(self.rtv.clone())]), None);
            c.RSSetViewports(Some(&[D3D11_VIEWPORT {
                TopLeftX: area.left as f32,
                TopLeftY: area.top as f32,
                Width: (area.right - area.left) as f32,
                Height: (area.bottom - area.top) as f32,
                MaxDepth: 1.0,
                ..Default::default()
            }]));
            c.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            c.VSSetShader(&self.vs, None);
            c.PSSetShader(&self.ps, None);
            c.PSSetConstantBuffers(0, Some(&[Some(self.params.clone())]));
            c.PSSetShaderResources(
                0,
                Some(&[Some(self.desk_view.clone()), self.backdrop.clone()]),
            );
            c.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
            c.Draw(3, 0);
            // Unbound so that the next capture can write to it.
            c.PSSetShaderResources(0, Some(&[None]));
            c.OMSetRenderTargets(None, None);

            self.d2d.BeginDraw();
            self.d2d
                .PushAxisAlignedClip(&d2d_rect(scene.rect), D2D1_ANTIALIAS_MODE_ALIASED);
            self.content(scene);
            self.d2d.PopAxisAlignedClip();
            self.d2d.EndDraw(None, None)?;
            let last = self.drawn.replace(area);
            // What the previous picture covered must be shown as cleared.
            let mut dirty = last.map(|l| RECT {
                left: l.left.min(area.left),
                top: l.top.min(area.top),
                right: l.right.max(area.right),
                bottom: l.bottom.max(area.bottom),
            });
            let changes = DXGI_PRESENT_PARAMETERS {
                DirtyRectsCount: dirty.is_some() as u32,
                pDirtyRects: dirty.as_mut().map_or(std::ptr::null_mut(), |d| d),
                ..Default::default()
            };
            self.swap.Present1(1, DXGI_PRESENT(0), &changes).ok()
        }
    }

    fn content(&self, scene: &Scene) {
        let r = scene.rect;
        let k = scene.closed_scale;
        let scaled = Matrix3x2 {
            m11: k,
            m22: k,
            m31: r.x * (1.0 - k),
            m32: r.y * (1.0 - k),
            ..Default::default()
        };
        unsafe { self.d2d.SetTransform(&scaled) };
        self.closed(
            scene,
            Rect {
                w: r.w / k,
                h: r.h / k,
                ..r
            },
        );
        unsafe { self.d2d.SetTransform(&Matrix3x2::identity()) };
        self.card(scene);
    }

    fn closed(&self, scene: &Scene, r: Rect) {
        let look = &scene.look;
        let closed = (1.0 - scene.progress * 3.0).clamp(0.0, 1.0);
        if closed > 0.0 && !scene.handle {
            let line = Rect {
                x: r.x,
                y: r.y,
                w: r.w,
                h: 34.0,
            };
            if let Some(c) = scene.sensor {
                let dot = D2D1_ELLIPSE {
                    point: Vector2 {
                        x: r.x + r.w - 13.0,
                        y: r.y + 17.0,
                    },
                    radiusX: 3.5,
                    radiusY: 3.5,
                };
                unsafe {
                    let c = look.visible([c.r, c.g, c.b]);
                    self.brush.SetColor(&d2d_color(c, closed));
                    self.d2d.FillEllipse(&dot, &self.brush);
                }
            }
            match scene.track {
                _ if let Some(f) = scene.flash => self.flash(look, f, line, closed),
                _ if let Some(call) = scene.call => self.call(look, call, line, closed),
                _ if let Some(s) = scene.status => self.text(look, s, &self.centered, line, closed),
                Some(t) => {
                    self.picture(
                        look,
                        Rect {
                            x: r.x + 8.0,
                            y: r.y + 6.0,
                            w: 22.0,
                            h: 22.0,
                        },
                        6.0,
                        closed,
                    );
                    // Clear of the sensor dot.
                    let sound = Rect {
                        x: line.x + line.w - 47.0,
                        y: line.y + 9.0,
                        w: 26.0,
                        h: 16.0,
                    };
                    self.visual(scene, sound, closed);
                    let taken = if scene.levels.is_some() { 91.0 } else { 52.0 };
                    let area = Rect {
                        x: line.x + 38.0,
                        w: line.w - taken,
                        ..line
                    };
                    self.text(look, &t.title, &self.body, area, closed);
                }
                None => match scene.rest {
                    Shown::Text(t) => {
                        // Clear of the round ends.
                        let area = Rect {
                            x: line.x + 10.0,
                            w: line.w - 20.0,
                            ..line
                        };
                        self.text(look, t, &self.centered, area, closed);
                    }
                    Shown::Pet(moment) => self.pet(look, *moment, line, closed),
                },
            }
        }
    }

    /// In the places of the cover, of the title and of the visualiser.
    fn call(
        &self,
        look: &Look,
        call: (&crate::call_apps::App, &str, &str),
        line: Rect,
        alpha: f32,
    ) {
        let (app, name, time) = call;
        let square = Rect {
            x: line.x + 8.0,
            y: line.y + 6.0,
            w: 22.0,
            h: 22.0,
        };
        let back = rgb(app.color);
        let shape = D2D1_ROUNDED_RECT {
            rect: d2d_rect(square),
            radiusX: 6.0,
            radiusY: 6.0,
        };
        unsafe {
            self.brush.SetColor(&d2d_color(back, alpha));
            self.d2d.FillRoundedRectangle(&shape, &self.brush);
        }
        let initial = app.initial().to_string();
        self.label(&initial, &self.centered, square, Look::on(back), alpha);
        // Clear of the sensor dot.
        let wide = if time.is_empty() { 0.0 } else { 58.0 };
        let clock = Rect {
            x: line.x + line.w - 22.0 - wide,
            w: wide,
            ..line
        };
        let area = Rect {
            x: line.x + 38.0,
            w: clock.x - line.x - 38.0,
            ..line
        };
        self.text(look, name, &self.body, area, alpha);
        self.text(look, time, &self.centered, clock, alpha);
    }

    fn pet(&self, look: &Look, moment: u32, line: Rect, alpha: f32) {
        const P: f32 = rest::POINT;
        let (x, left, sprite) = rest::pet(moment);
        let wide = sprite[0].len();
        let corner = line.x + line.w / 2.0 + (x as f32 - wide as f32 / 2.0) * P;
        let top = line.y + (line.h - sprite.len() as f32 * P) / 2.0;
        // Its points touch: smooth edges would show lines between them.
        unsafe { self.d2d.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED) };
        for (row, points) in sprite.iter().enumerate() {
            for (i, point) in points.bytes().enumerate() {
                let color = match point {
                    b'#' => look.ink,
                    b'+' => look.accent.unwrap_or(look.visible([0.9, 0.35, 0.3])),
                    _ => continue,
                };
                let at = if left { wide - 1 - i } else { i };
                let r = Rect {
                    x: corner + at as f32 * P,
                    y: top + row as f32 * P,
                    w: P,
                    h: P,
                };
                unsafe {
                    self.brush.SetColor(&d2d_color(color, alpha));
                    self.d2d.FillRectangle(&d2d_rect(r), &self.brush);
                }
            }
        }
        unsafe { self.d2d.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE) };
    }

    fn flash(&self, look: &Look, f: &Flash, line: Rect, alpha: f32) {
        let Some(level) = f.level else {
            // Clear of the round ends and of the sensor dot.
            let area = Rect {
                x: line.x + 20.0,
                w: line.w - 40.0,
                ..line
            };
            self.text(look, &f.text, &self.centered, area, alpha);
            return;
        };
        let label = Rect {
            x: line.x + 16.0,
            w: 84.0,
            ..line
        };
        self.text(look, &f.text, &self.body, label, alpha);
        let bar = Rect {
            x: line.x + 104.0,
            y: line.y + 14.5,
            w: line.w - 128.0,
            h: 5.0,
        };
        self.pill(look, bar, 0.25 * alpha);
        if level > 0.0 {
            let w = (bar.w * level).max(bar.h);
            self.bar(look, Rect { w, ..bar }, alpha);
        }
    }

    fn paint(&self, look: &Look, alpha: f32) {
        unsafe { self.brush.SetColor(&d2d_color(look.ink, alpha)) };
    }

    fn text(&self, look: &Look, text: &str, format: &IDWriteTextFormat, area: Rect, alpha: f32) {
        self.label(text, format, area, look.ink, alpha);
    }

    fn label(&self, text: &str, format: &IDWriteTextFormat, area: Rect, color: Rgb, alpha: f32) {
        let wide: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            self.brush.SetColor(&d2d_color(color, alpha));
            self.d2d.DrawText(
                &wide,
                format,
                &d2d_rect(area),
                &self.brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                DWRITE_MEASURING_MODE_NATURAL,
            )
        };
    }

    fn pill(&self, look: &Look, r: Rect, alpha: f32) {
        self.paint(look, alpha);
        self.fill_pill(r);
    }

    /// A mark in the accent colour, or in that of the text.
    fn bar(&self, look: &Look, r: Rect, alpha: f32) {
        let color = look.accent.unwrap_or(look.ink);
        unsafe { self.brush.SetColor(&d2d_color(color, alpha)) };
        self.fill_pill(r);
    }

    /// With the current colour.
    fn fill_pill(&self, r: Rect) {
        let shape = D2D1_ROUNDED_RECT {
            rect: d2d_rect(r),
            radiusX: r.h / 2.0,
            radiusY: r.h / 2.0,
        };
        unsafe { self.d2d.FillRoundedRectangle(&shape, &self.brush) };
    }

    fn picture(&self, look: &Look, r: Rect, radius: f32, alpha: f32) {
        let shape = D2D1_ROUNDED_RECT {
            rect: d2d_rect(r),
            radiusX: radius,
            radiusY: radius,
        };
        unsafe {
            let Some(cover) = &self.cover else {
                self.paint(look, 0.15 * alpha);
                self.d2d.FillRoundedRectangle(&shape, &self.brush);
                return;
            };
            let k = r.w / COVER as f32;
            cover.SetTransform(&Matrix3x2 {
                m11: k,
                m12: 0.0,
                m21: 0.0,
                m22: k,
                m31: r.x,
                m32: r.y,
            });
            cover.SetOpacity(alpha);
            self.d2d.FillRoundedRectangle(&shape, cover);
        }
    }

    /// Writes the last drawn picture as a BMP, for checks: glass is hidden from screenshots.
    pub fn dump(&self, path: &std::path::Path) -> Result<()> {
        unsafe {
            let back: ID3D11Texture2D = self.swap.GetBuffer(0)?;
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            back.GetDesc(&mut desc);
            desc.Usage = D3D11_USAGE_STAGING;
            desc.BindFlags = 0;
            desc.MiscFlags = 0;
            desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            let mut copy = None;
            self.device.CreateTexture2D(&desc, None, Some(&mut copy))?;
            let copy = copy.unwrap();
            self.ctx.CopyResource(&copy, &back);
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            self.ctx.Map(&copy, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
            let (w, h) = self.size;
            let mut out = Vec::from(*b"BM");
            for v in [
                54 + w * h * 4,
                0,
                54,
                40,
                w,
                h.wrapping_neg(),
                1 | 32 << 16,
                0,
                0,
                0,
                0,
                0,
                0,
            ] {
                out.extend(v.to_le_bytes());
            }
            for y in 0..h {
                let row = map.pData.cast::<u8>().add((y * map.RowPitch) as usize);
                out.extend(std::slice::from_raw_parts(row, w as usize * 4));
            }
            self.ctx.Unmap(&copy, 0);
            std::fs::write(path, out).map_err(|_| Error::from(E_FAIL))
        }
    }
}
