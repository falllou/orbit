//! The icon of ORBIT among those of the notification area: a click opens the settings, a right click
//! the menu. The arrow of our bar shows it too, as that of any program.

use windows::Win32::Foundation::HWND;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::PCWSTR;

/// What the icon sends to its window: the low word of `lParam` is one of the two below.
pub const MESSAGE: u32 = WM_APP + 2;
pub const MENU: u32 = WM_CONTEXTMENU;
pub const CHOSEN: [u32; 2] = [NIN_SELECT, NIN_SELECT | NINF_KEY];

pub struct TrayIcon(HWND);

impl TrayIcon {
    pub fn new(window: HWND) -> TrayIcon {
        let icon = TrayIcon(window);
        icon.show();
        icon
    }

    /// Again after a new taskbar asked for it. While there is none, nothing: it asks once there.
    pub fn show(&self) {
        let mut data = self.data();
        data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
        data.uCallbackMessage = MESSAGE;
        for (to, c) in data.szTip.iter_mut().zip("ORBIT".encode_utf16()) {
            *to = c;
        }
        unsafe {
            // See `build.rs`.
            let module = GetModuleHandleW(None).unwrap_or_default();
            data.hIcon = LoadIconW(Some(module.into()), PCWSTR(1 as _)).unwrap_or_default();
            let _ = Shell_NotifyIconW(NIM_ADD, &data);
            data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            let _ = Shell_NotifyIconW(NIM_SETVERSION, &data);
        }
    }

    fn data(&self) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.0,
            uID: 1,
            ..Default::default()
        }
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &self.data()) };
    }
}
