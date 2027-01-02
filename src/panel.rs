//! A window drawn with Direct2D, for what lives outside the island: widgets, bands, drawers.
//!
//! A module creates its panels on its own thread and runs the loop itself:
//! ```ignore
//! let mut p = Panel::new(Options { layer: Layer::Top, ..Default::default() })?;
//! p.place(x, y, 300.0, 80.0)?;
//! p.draw(|c| { c.fill(area, 16.0, BLACK); c.text("Hi", area, &Text::default()); })?;
//! while let Some(events) = panel::wait(None) { for (window, input) in events { … } }
//! ```
//! Nothing is drawn, and the thread sleeps, until the module asks.

use crate::fonts::{self, Font};
use crate::logic::Rect;
use crate::look::Look;
use crate::thumbs::Thumb;
use std::cell::{Cell, RefCell};
use std::sync::{Once, OnceLock};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dwm::{
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Error, PCWSTR, Result, w};
use windows_numerics::Vector2;

pub type Color = D2D1_COLOR_F;

pub const fn color(rgb: u32, a: f32) -> Color {
    Color {
        r: (rgb >> 16 & 0xff) as f32 / 255.0,
        g: (rgb >> 8 & 0xff) as f32 / 255.0,
        b: (rgb & 0xff) as f32 / 255.0,
        a,
    }
}

pub const WHITE: Color = color(0xffffff, 1.0);
pub const BLACK: Color = color(0x000000, 1.0);

#[derive(Clone, Copy, Default, PartialEq)]
pub enum Layer {
    #[default]
    Top,
    /// Behind every window, on the desktop.
    Desktop,
}

#[derive(Clone, Copy, Default)]
pub struct Options {
    pub layer: Layer,
    /// Clicks go to what is below.
    pub click_through: bool,
    /// Takes the keyboard when clicked. Without it, the panel never steals the focus.
    pub keyboard: bool,
    /// Left out of screenshots and recordings.
    pub private: bool,
    /// An opaque window with rounded corners, that can hold the window of a page. `Input::Screen`
    /// also asks to draw it again.
    pub solid: bool,
    /// See `Canvas::look`.
    pub look: Option<Look>,
}

/// Points are in the units of `Canvas`, from the corner of the panel.
#[derive(Clone, Debug, PartialEq)]
pub enum Input {
    Move(f32, f32),
    Leave,
    Down(f32, f32),
    Up(f32, f32),
    RightUp(f32, f32),
    MiddleUp(f32, f32),
    /// 120 for one notch, down is positive.
    Wheel(i32),
    /// A virtual key goes down.
    Key(VIRTUAL_KEY),
    Text(char),
    /// The keyboard went to another window.
    Blur,
    /// Screens, or the scale of this one, changed: place and draw again. Also when Explorer
    /// starts again, which destroys the panels of `Layer::Desktop`: make them again.
    Screen,
    /// The clock of Windows was set, or its time zone.
    Clock,
    /// A registered hotkey (`RegisterHotKey` with no window, from this thread).
    Hotkey(i32),
    /// Another thread called `Waker::wake`. The window is null.
    Wake,
    /// Asked by Windows, such as when the session ends.
    Close,
}

thread_local! {
    static QUEUE: RefCell<Vec<(HWND, Input)>> = const { RefCell::new(Vec::new()) };
    /// Half of a character that takes two messages.
    static HIGH: Cell<u16> = const { Cell::new(0) };
}

const WAKE: u32 = WM_APP + 0x77;

/// Wakes the `wait` of a module from any other thread.
#[derive(Clone, Copy)]
pub struct Waker(u32);

impl Waker {
    /// To be made on the thread that waits.
    pub fn here() -> Waker {
        let mut msg = MSG::default();
        // Creates the queue of the thread: a message posted before it exists is lost.
        let _ = unsafe { PeekMessageW(&mut msg, None, WM_USER, WM_USER, PM_NOREMOVE) };
        Waker(unsafe { GetCurrentThreadId() })
    }

    pub fn wake(self) {
        let _ = unsafe { PostThreadMessageW(self.0, WAKE, WPARAM(0), LPARAM(0)) };
    }
}

/// Sleeps until something happens. Empty after `timeout`, `None` once Windows ends the loop.
pub fn wait(timeout: Option<Duration>) -> Option<Vec<(HWND, Input)>> {
    wait_for(timeout, &[])
}

/// The same for the loop of a menu made of these windows: the last one has the keyboard, and the
/// clicks on the other windows of this thread are lost. A right click still opens another menu.
pub fn wait_in(menus: &[HWND], timeout: Duration) -> Option<Vec<(HWND, Input)>> {
    wait_for(Some(timeout), menus)
}

/// Gives back to the next `wait` what was not for the menu.
pub fn again(events: Vec<(HWND, Input)>) {
    QUEUE.with_borrow_mut(|q| drop(q.splice(..0, events)));
}

fn wait_for(timeout: Option<Duration>, menus: &[HWND]) -> Option<Vec<(HWND, Input)>> {
    let end = timeout.map(|t| Instant::now() + t);
    loop {
        let mut msg = MSG::default();
        while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
            if let Some(menu) = menus.last() {
                match msg.message {
                    WM_KEYFIRST..=WM_KEYLAST => msg.hwnd = *menu,
                    WM_LBUTTONDOWN | WM_LBUTTONUP | WM_LBUTTONDBLCLK | WM_MBUTTONDOWN
                    | WM_MBUTTONUP | WM_MOUSEWHEEL
                        if !menus.contains(&msg.hwnd) =>
                    {
                        continue;
                    }
                    _ => {}
                }
            }
            match msg.message {
                WM_QUIT => return None,
                WAKE if msg.hwnd.is_invalid() => push(HWND::default(), Input::Wake),
                // One with a window is for its procedure.
                WM_HOTKEY if msg.hwnd.is_invalid() => {
                    push(msg.hwnd, Input::Hotkey(msg.wParam.0 as i32))
                }
                _ => unsafe {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                },
            }
        }
        let events = QUEUE.take();
        if !events.is_empty() {
            return Some(events);
        }
        let left = match end {
            None => u32::MAX,
            Some(end) => match end.saturating_duration_since(Instant::now()) {
                Duration::ZERO => return Some(events),
                // Rounded up, or the last fraction of a millisecond would spin.
                left => (left.as_millis() + 1).min(u32::MAX as u128 - 1) as u32,
            },
        };
        unsafe { MsgWaitForMultipleObjectsEx(None, left, QS_ALLINPUT, MWMO_INPUTAVAILABLE) };
    }
}

fn push(window: HWND, input: Input) {
    QUEUE.with_borrow_mut(|q| {
        // Only the last place of the pointer counts.
        if let (Input::Move(..), Some((w, last @ Input::Move(..)))) = (&input, q.last_mut())
            && *w == window
        {
            *last = input;
            return;
        }
        q.push((window, input));
    });
}

fn taskbar_created() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) })
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let scale = || unsafe { GetDpiForWindow(hwnd) } as f32 / 96.0;
    let at = || {
        (
            (lp.0 & 0xffff) as i16 as f32 / scale(),
            ((lp.0 >> 16) & 0xffff) as i16 as f32 / scale(),
        )
    };
    match msg {
        WM_MOUSEMOVE => {
            let mut track = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            let _ = unsafe { TrackMouseEvent(&mut track) };
            push(hwnd, Input::Move(at().0, at().1));
        }
        WM_MOUSELEAVE => push(hwnd, Input::Leave),
        WM_LBUTTONDOWN => {
            unsafe { SetCapture(hwnd) };
            push(hwnd, Input::Down(at().0, at().1));
        }
        WM_LBUTTONUP => {
            let _ = unsafe { ReleaseCapture() };
            push(hwnd, Input::Up(at().0, at().1));
        }
        WM_RBUTTONUP => push(hwnd, Input::RightUp(at().0, at().1)),
        WM_MBUTTONUP => push(hwnd, Input::MiddleUp(at().0, at().1)),
        WM_MOUSEWHEEL => push(hwnd, Input::Wheel(-((wp.0 >> 16) as u16 as i16 as i32))),
        WM_KEYDOWN => push(hwnd, Input::Key(VIRTUAL_KEY(wp.0 as u16))),
        // Shift+F10 is the menu key of keyboards that have none.
        WM_SYSKEYDOWN
            if wp.0 == VK_F10.0 as usize && unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0 =>
        {
            push(hwnd, Input::Key(VK_APPS))
        }
        WM_CHAR => {
            let unit = wp.0 as u16;
            if (0xD800..0xDC00).contains(&unit) {
                HIGH.set(unit);
            } else {
                let pair = [HIGH.take(), unit];
                let units = if pair[0] == 0 { &pair[1..] } else { &pair[..] };
                for c in char::decode_utf16(units.iter().copied()).flatten() {
                    if !c.is_control() {
                        push(hwnd, Input::Text(c));
                    }
                }
            }
        }
        WM_KILLFOCUS => push(hwnd, Input::Blur),
        WM_DISPLAYCHANGE | WM_DPICHANGED => push(hwnd, Input::Screen),
        WM_TIMECHANGE => push(hwnd, Input::Clock),
        WM_MOUSEACTIVATE => {
            let ex = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32;
            let quiet = ex & WS_EX_NOACTIVATE.0 != 0;
            return LRESULT(if quiet { MA_NOACTIVATE } else { MA_ACTIVATE } as isize);
        }
        WM_WINDOWPOSCHANGING => {
            // SAFETY: Windows gives a WINDOWPOS with this message.
            let pos = unsafe { &mut *(lp.0 as *mut WINDOWPOS) };
            let desktop = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } == 1;
            if desktop {
                pos.hwndInsertAfter = HWND_BOTTOM;
                pos.flags &= !SWP_NOZORDER;
                // "Show desktop" sends windows there to hide them.
                if pos.x <= -30_000 {
                    pos.flags |= SWP_NOMOVE | SWP_NOSIZE;
                    pos.flags &= !SWP_HIDEWINDOW;
                }
            }
        }
        WM_CLOSE => push(hwnd, Input::Close),
        // Explorer started again: what belonged to the previous desktop is gone.
        _ if msg == taskbar_created() => push(hwnd, Input::Screen),
        WM_PAINT => {
            // Windows keeps the content of a layered window, not of another.
            let ex = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32;
            if ex & WS_EX_LAYERED.0 == 0 {
                push(hwnd, Input::Screen);
            }
            return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
        }
        _ => return unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
    LRESULT(0)
}

pub struct Panel {
    pub window: HWND,
    solid: bool,
    write: IDWriteFactory,
    target: ID2D1DCRenderTarget,
    brush: ID2D1SolidColorBrush,
    dc: HDC,
    bitmap: Option<HBITMAP>,
    /// In pixels.
    size: SIZE,
    /// In the units of `Canvas`.
    asked: (f32, f32),
    /// See `Canvas::look`.
    pub look: Option<Look>,
    /// How much of the panel is seen, from 0 to 1. For those that are not `solid`.
    pub fade: f32,
}

impl Panel {
    /// Hidden until its first `draw`.
    pub fn new(options: Options) -> Result<Panel> {
        static CLASS: Once = Once::new();
        let class = w!("orbit-panel");
        unsafe {
            let module: HINSTANCE = GetModuleHandleW(None)?.into();
            CLASS.call_once(|| {
                RegisterClassW(&WNDCLASSW {
                    lpfnWndProc: Some(wndproc),
                    hInstance: module,
                    hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                    // See `build.rs`.
                    hIcon: LoadIconW(Some(module), PCWSTR(1 as _)).unwrap_or_default(),
                    lpszClassName: class,
                    ..Default::default()
                });
            });
            let mut ex = WS_EX_TOOLWINDOW;
            if !options.solid {
                ex |= WS_EX_LAYERED;
            }
            if options.layer == Layer::Top {
                ex |= WS_EX_TOPMOST;
            }
            if options.click_through {
                ex |= WS_EX_TRANSPARENT;
            }
            if !options.keyboard {
                ex |= WS_EX_NOACTIVATE;
            }
            // Owned by the desktop, a panel stays above it when the user shows the desktop. Windows
            // then ties the input of this thread to the one of the desktop: it must never block.
            let owner = (options.layer == Layer::Desktop).then(|| GetShellWindow());
            let window = CreateWindowExW(
                ex,
                class,
                w!("ORBIT"),
                WS_POPUP | WS_CLIPCHILDREN,
                0,
                0,
                1,
                1,
                owner.filter(|w| !w.is_invalid()),
                None,
                Some(module),
                None,
            )?;
            if options.layer == Layer::Desktop {
                SetWindowLongPtrW(window, GWLP_USERDATA, 1);
            }
            if options.solid {
                let round = DWMWCP_ROUND;
                // Windows 10 has no rounded corners: the window stays square there.
                let _ = DwmSetWindowAttribute(
                    window,
                    DWMWA_WINDOW_CORNER_PREFERENCE,
                    (&raw const round).cast(),
                    size_of_val(&round) as u32,
                );
            }
            let parts = || -> Result<_> {
                if options.private {
                    SetWindowDisplayAffinity(window, WDA_EXCLUDEFROMCAPTURE)?;
                }
                let factory: ID2D1Factory =
                    D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
                let target = factory.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
                    // These windows are small, and their pixels end up in main memory anyway: the
                    // graphics driver would cost each of them many megabytes.
                    r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                    },
                    ..Default::default()
                })?;
                target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
                let brush = target.CreateSolidColorBrush(&WHITE, None)?;
                let write = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
                Ok((target, brush, write))
            }();
            let (target, brush, write) = parts.inspect_err(|_| {
                let _ = DestroyWindow(window);
            })?;
            Ok(Panel {
                window,
                solid: options.solid,
                write,
                target,
                brush,
                dc: CreateCompatibleDC(None),
                bitmap: None,
                size: SIZE::default(),
                asked: (0.0, 0.0),
                look: options.look,
                fade: 1.0,
            })
        }
    }

    /// Pixels for one unit of `Canvas`, on the screen the panel is on.
    pub fn scale(&self) -> f32 {
        unsafe { GetDpiForWindow(self.window) as f32 / 96.0 }
    }

    /// Moves the corner to a pixel of the desktop. The size is in the units of `Canvas`.
    pub fn place(&mut self, x: i32, y: i32, w: f32, h: f32) -> Result<()> {
        let flags = SWP_NOACTIVATE | SWP_NOZORDER;
        self.asked = (w, h);
        // The first move may change the screen, thus the scale.
        for _ in 0..2 {
            let s = self.scale();
            let (w, h) = ((w * s).round() as i32, (h * s).round() as i32);
            unsafe { SetWindowPos(self.window, None, x, y, w.max(1), h.max(1), flags)? };
        }
        Ok(())
    }

    fn canvas(&self) -> Canvas<'_> {
        Canvas {
            target: &self.target,
            brush: &self.brush,
            write: &self.write,
            w: self.asked.0,
            h: self.asked.1,
            look: self.look,
        }
    }

    /// `Canvas::measure` on one line, before anything is drawn.
    pub fn measure(&self, text: &str, style: &Text) -> (f32, f32) {
        self.canvas().measure(text, 10_000.0, style)
    }

    pub fn hide(&self) {
        let _ = unsafe { ShowWindow(self.window, SW_HIDE) };
    }

    /// Shows the panel with this content, which replaces the whole previous one.
    pub fn draw(&mut self, content: impl FnOnce(&Canvas)) -> Result<()> {
        let scale = self.scale();
        let size = SIZE {
            cx: ((self.asked.0 * scale).round() as i32).max(1),
            cy: ((self.asked.1 * scale).round() as i32).max(1),
        };
        unsafe {
            if self.bitmap.is_none() || size != self.size {
                let info = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: size.cx,
                        biHeight: -size.cy,
                        biPlanes: 1,
                        biBitCount: 32,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                let mut bits = std::ptr::null_mut();
                let new = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
                SelectObject(self.dc, new.into());
                if let Some(old) = self.bitmap.replace(new) {
                    let _ = DeleteObject(old.into());
                }
                self.size = size;
            }
            let all = RECT {
                left: 0,
                top: 0,
                right: size.cx,
                bottom: size.cy,
            };
            self.target.BindDC(self.dc, &all)?;
            self.target.SetDpi(96.0 * scale, 96.0 * scale);
            self.target.BeginDraw();
            self.target.Clear(Some(&color(0, 0.0)));
            content(&self.canvas());
            self.target.EndDraw(None, None)?;
            if self.solid {
                let _ = ShowWindow(self.window, SW_SHOWNOACTIVATE);
                let to = GetDC(Some(self.window));
                let copied = BitBlt(to, 0, 0, size.cx, size.cy, Some(self.dc), 0, 0, SRCCOPY);
                ReleaseDC(Some(self.window), to);
                return copied;
            }
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                SourceConstantAlpha: (self.fade * 255.0) as u8,
                AlphaFormat: AC_SRC_ALPHA as u8,
                ..Default::default()
            };
            UpdateLayeredWindow(
                self.window,
                None,
                None,
                Some(&size),
                Some(self.dc),
                Some(&POINT::default()),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )?;
            let _ = ShowWindow(self.window, SW_SHOWNOACTIVATE);
        }
        Ok(())
    }

    /// Writes what was last drawn as a bitmap file, for the probes.
    pub fn save(&self, path: &std::path::Path) -> Result<()> {
        let (w, h) = (self.size.cx, self.size.cy);
        let bitmap = self.bitmap.ok_or(Error::from(E_FAIL))?;
        let mut info = BITMAP::default();
        let room = size_of::<BITMAP>() as i32;
        let to = Some((&raw mut info).cast());
        let read = unsafe { GdiFlush().as_bool() && GetObjectW(bitmap.into(), room, to) == room };
        if !read || info.bmBits.is_null() {
            return Err(E_FAIL.into());
        }
        // SAFETY: a bitmap of `draw` has `h` lines of `w` pixels there, as long as it lives.
        let pixels =
            unsafe { std::slice::from_raw_parts(info.bmBits.cast::<u8>(), (w * h * 4) as usize) };
        let mut out = Vec::from(*b"BM");
        let size = 54 + pixels.len() as i32;
        for v in [size, 0, 54, 40, w, -h, 1 | 32 << 16, 0, 0, 0, 0, 0, 0] {
            out.extend(v.to_le_bytes());
        }
        out.extend(pixels);
        std::fs::write(path, out).map_err(|_| E_FAIL.into())
    }

    /// Decodes a picture for `Canvas::picture`. Only for this panel. Needs COM on the thread.
    pub fn load(&self, bytes: &[u8]) -> Result<ID2D1Bitmap> {
        unsafe {
            let wic: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let stream = SHCreateMemStream(Some(bytes)).ok_or_else(Error::from_thread)?;
            let decoder = wic.CreateDecoderFromStream(
                &stream,
                std::ptr::null(),
                WICDecodeMetadataCacheOnDemand,
            )?;
            let converted = wic.CreateFormatConverter()?;
            converted.Initialize(
                &decoder.GetFrame(0)?,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeCustom,
            )?;
            self.target.CreateBitmapFromWicBitmap(&converted, None)
        }
    }

    /// The same for a preview, which is decoded already.
    pub fn thumb(&self, t: &Thumb) -> Result<ID2D1Bitmap> {
        let size = D2D_SIZE_U {
            width: t.w,
            height: t.h,
        };
        let kind = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        let pixels = Some(t.pixels.as_ptr().cast());
        // SAFETY: a preview has `h` lines of `w` pixels of four bytes.
        unsafe { self.target.CreateBitmap(size, pixels, t.w * 4, &kind) }
    }
}

impl Drop for Panel {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.window);
            let _ = DeleteDC(self.dc);
            if let Some(b) = self.bitmap {
                let _ = DeleteObject(b.into());
            }
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy)]
pub struct Text {
    pub font: Font,
    pub size: f32,
    pub bold: bool,
    pub align: Align,
    pub color: Color,
    /// Several lines from the top, instead of one in the middle.
    pub wrap: bool,
}

impl Default for Text {
    fn default() -> Text {
        Text {
            font: Font::Text,
            size: 13.0,
            bold: false,
            align: Align::Left,
            color: WHITE,
            wrap: false,
        }
    }
}

/// What `Panel::draw` draws on; the card of the island makes its own. The Direct2D target is there
/// for what has no helper.
pub struct Canvas<'a> {
    pub target: &'a ID2D1RenderTarget,
    pub brush: &'a ID2D1SolidColorBrush,
    pub write: &'a IDWriteFactory,
    pub w: f32,
    pub h: f32,
    /// The theme to follow: what is drawn is made for the black one.
    pub look: Option<Look>,
}

impl Canvas<'_> {
    /// The colour on the theme of the canvas.
    pub fn tint(&self, c: Color) -> Color {
        let Some(look) = &self.look else {
            return c;
        };
        let [r, g, b] = look.turn([c.r, c.g, c.b]);
        Color { r, g, b, a: c.a }
    }

    pub fn paint(&self, c: Color) -> &ID2D1SolidColorBrush {
        unsafe { self.brush.SetColor(&self.tint(c)) };
        self.brush
    }

    pub fn fill(&self, r: Rect, radius: f32, c: Color) {
        let r = rounded(r, radius);
        unsafe { self.target.FillRoundedRectangle(&r, self.paint(c)) };
    }

    /// What `content` draws, only inside of `r`.
    pub fn clip(&self, r: Rect, content: impl FnOnce()) {
        let mode = D2D1_ANTIALIAS_MODE_ALIASED;
        unsafe { self.target.PushAxisAlignedClip(&edges(r), mode) };
        content();
        unsafe { self.target.PopAxisAlignedClip() };
    }

    pub fn outline(&self, r: Rect, radius: f32, width: f32, c: Color) {
        let r = rounded(r, radius);
        let brush = self.paint(c);
        unsafe { self.target.DrawRoundedRectangle(&r, brush, width, None) };
    }

    pub fn line(&self, a: (f32, f32), b: (f32, f32), width: f32, c: Color) {
        let (a, b) = (Vector2 { x: a.0, y: a.1 }, Vector2 { x: b.0, y: b.1 });
        unsafe { self.target.DrawLine(a, b, self.paint(c), width, None) };
    }

    pub fn circle(&self, center: (f32, f32), radius: f32, c: Color) {
        let ellipse = D2D1_ELLIPSE {
            point: Vector2 {
                x: center.0,
                y: center.1,
            },
            radiusX: radius,
            radiusY: radius,
        };
        unsafe { self.target.FillEllipse(&ellipse, self.paint(c)) };
    }

    /// Stretched to `r`.
    pub fn picture(&self, picture: &ID2D1Bitmap, r: Rect, alpha: f32) {
        let mode = D2D1_BITMAP_INTERPOLATION_MODE_LINEAR;
        unsafe {
            self.target
                .DrawBitmap(picture, Some(&edges(r)), alpha, mode, None)
        };
    }

    /// Cut with an ellipsis when too long.
    pub fn text(&self, text: &str, r: Rect, style: &Text) {
        let Ok(layout) = self.layout(text, r.w, r.h, style) else {
            return;
        };
        let at = Vector2 { x: r.x, y: r.y };
        let options = D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT;
        unsafe {
            self.target
                .DrawTextLayout(at, &layout, self.paint(style.color), options)
        };
    }

    /// Size the text takes, in at most `width`.
    pub fn measure(&self, text: &str, width: f32, style: &Text) -> (f32, f32) {
        let mut m = DWRITE_TEXT_METRICS::default();
        // Set to the right of an endless line, a text has no width left on Windows.
        let style = &Text {
            align: Align::Left,
            ..*style
        };
        if let Ok(layout) = self.layout(text, width, f32::MAX, style) {
            let _ = unsafe { layout.GetMetrics(&mut m) };
        }
        (m.widthIncludingTrailingWhitespace, m.height)
    }

    pub fn layout(&self, text: &str, w: f32, h: f32, style: &Text) -> Result<IDWriteTextLayout> {
        unsafe {
            let weight = if style.bold {
                DWRITE_FONT_WEIGHT_SEMI_BOLD
            } else {
                DWRITE_FONT_WEIGHT_NORMAL
            };
            let f = fonts::format(self.write, style.font, weight, style.size)?;
            f.SetTextAlignment(match style.align {
                Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
                Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
            })?;
            if !style.wrap {
                f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            }
            let dots = self.write.CreateEllipsisTrimmingSign(&f)?;
            f.SetTrimming(
                &DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    ..Default::default()
                },
                &dots,
            )?;
            let text: Vec<u16> = text.encode_utf16().collect();
            self.write
                .CreateTextLayout(&text, &f, w.max(0.0), h.max(0.0))
        }
    }
}

fn edges(r: Rect) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.x,
        top: r.y,
        right: r.x + r.w,
        bottom: r.y + r.h,
    }
}

fn rounded(r: Rect, radius: f32) -> D2D1_ROUNDED_RECT {
    let radius = radius.min(r.w / 2.0).min(r.h / 2.0);
    D2D1_ROUNDED_RECT {
        rect: edges(r),
        radiusX: radius,
        radiusY: radius,
    }
}

/// `--probe-panel`: shows a panel for three seconds and saves nothing.
pub fn probe() -> Result<()> {
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
    let mut p = Panel::new(Options::default())?;
    p.place(200, 200, 260.0, 90.0)?;
    let end = Instant::now() + Duration::from_secs(3);
    let mut count = 0;
    loop {
        p.draw(|c| {
            let all = Rect {
                x: 0.0,
                y: 0.0,
                w: c.w,
                h: c.h,
            };
            c.fill(all, 20.0, color(0x101014, 0.92));
            let centered = Text {
                align: Align::Center,
                bold: true,
                ..Default::default()
            };
            c.text(&format!("ORBIT : {count} événements"), all, &centered);
        })?;
        let left = end.saturating_duration_since(Instant::now());
        match wait(Some(left)) {
            Some(events) if !events.is_empty() && !left.is_zero() => count += events.len(),
            _ => return Ok(()),
        }
    }
}
