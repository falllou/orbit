//! What the drawer uses of WebView2, declared by hand: `webview2-com` 0.39 wants an older
//! `windows`. The numbers are places in the tables of the public WebView2.h (SDK 1.0.3800.47).
//!
//! No DLL comes with the app: the client library of the installed runtime is called directly, as
//! the loader of Microsoft does. That entry point is not documented, but every app that carries
//! an older loader depends on it.

use std::cell::Cell;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Shell::SHStrDupW;
use windows::core::{
    BOOL, GUID, HRESULT, HSTRING, IUnknown, IUnknown_Vtbl, Interface, PCWSTR, PWSTR, Result,
    implement, interface, s, w,
};

/// A new object, or a text, that a method gives through a pointer.
type Out = *mut *mut c_void;

macro_rules! com {
    ($($name:ident $iid:literal { $($slot:literal $method:ident($($a:ident: $t:ty),*);)* })*) => {$(
        #[derive(Clone)]
        #[repr(transparent)]
        pub struct $name(IUnknown);

        // SAFETY: a transparent owned pointer; its table begins with the one of IUnknown.
        unsafe impl Interface for $name {
            type Vtable = IUnknown_Vtbl;
            const IID: GUID = GUID::from_u128($iid);
        }

        impl $name {
            $(pub unsafe fn $method(&self, $($a: $t),*) -> Result<()> {
                type Method = unsafe extern "system" fn(*mut c_void, $($t),*) -> HRESULT;
                // SAFETY: the place and the arguments are those of WebView2.h.
                unsafe {
                    let table = *self.as_raw().cast::<*const *const c_void>();
                    let method = std::mem::transmute::<*const c_void, Method>(*table.add($slot));
                    method(self.as_raw(), $($a),*).ok()
                }
            })*
        }
    )*};
}

com! {
    Environment 0xb96d755e_0319_4e92_a296_23436f46a1fc {
        3 create_controller(window: HWND, handler: *mut c_void);
    }
    Controller 0x4d00c0d1_9434_4eb6_8078_8697a560334f {
        4 set_visible(on: BOOL);
        6 set_bounds(bounds: RECT);
        7 zoom(factor: *mut f64);
        8 set_zoom(factor: f64);
        12 move_focus(reason: i32);
        19 on_key(handler: *mut c_void, token: *mut i64);
        23 moved();
        24 close();
        25 core(core: Out);
    }
    Core 0x76eceacb_0462_4d94_ac83_423a6793775e {
        3 settings(settings: Out);
        4 source(uri: *mut PWSTR);
        5 navigate(uri: PCWSTR);
        7 on_navigation(handler: *mut c_void, token: *mut i64);
        11 on_source(handler: *mut c_void, token: *mut i64);
        23 on_permission(handler: *mut c_void, token: *mut i64);
        25 on_failure(handler: *mut c_void, token: *mut i64);
        31 reload();
        37 process(id: *mut u32);
        40 back();
        44 on_new_window(handler: *mut c_void, token: *mut i64);
        46 on_title(handler: *mut c_void, token: *mut i64);
        48 title(title: *mut PWSTR);
        54 full_screen(on: *mut BOOL);
    }
    Core3 0xa0d6df20_3b92_416d_aa0c_437a9c727857 {
        68 try_suspend(handler: *mut c_void);
        71 map_folder(host: PCWSTR, folder: PCWSTR, access: i32);
    }
    Core13 0xf75f09a8_667e_4983_88d6_c8773f315e84 {
        105 profile(profile: Out);
    }
    Settings2 0xee9a0f68_f46c_4e32_ac23_ef8cac224d2a {
        6 set_web_messages(on: BOOL);
        12 set_dev_tools(on: BOOL);
        16 set_host_objects(on: BOOL);
        21 agent(agent: *mut PWSTR);
        22 set_agent(agent: PCWSTR);
    }
    Profile7 0x7b4c7906_a1aa_4cb4_b723_db09f813d541 {
        22 add_extension(folder: PCWSTR, handler: *mut c_void);
        23 extensions(handler: *mut c_void);
    }
    ExtensionList 0x2ef3d2dc_bd5f_4f4d_90af_fd67798f0c2f {
        3 count(count: *mut u32);
        4 get(index: u32, extension: Out);
    }
    Extension 0x7ef7ffa0_fac5_462c_b189_3d9edbe575da {
        4 name(name: *mut PWSTR);
        5 remove(handler: *mut c_void);
    }
    PermissionArgs 0x973ae2ef_ff18_4894_8fb2_3c758f046810 {
        7 set_state(state: i32);
    }
    PermissionArgs3 0xe61670bc_3dce_4177_86d2_c629ae3cb6ac {
        3 uri(uri: *mut PWSTR);
        4 kind(kind: *mut i32);
        7 set_state(state: i32);
        8 deferral(deferral: Out);
        12 set_saved(on: BOOL);
    }
    NewWindowArgs 0x34acb11c_fc37_4418_9132_f9c21d1eafb9 {
        3 uri(uri: *mut PWSTR);
        6 set_handled(on: BOOL);
        8 by_user(on: *mut BOOL);
    }
    KeyArgs 0x9f760f8a_fb79_42be_9990_7b56900fa9c7 {
        3 kind(kind: *mut i32);
        4 key(key: *mut u32);
        8 set_handled(on: BOOL);
    }
    FailureArgs 0x8155a9a4_1474_4a86_8cae_151b0fa6b8ca {
        3 kind(kind: *mut i32);
    }
    Deferral 0xc10e7f7b_b585_46f0_a623_8befbf3e4ee0 {
        3 complete();
    }
}

pub const PERMISSION_ALLOW: i32 = 1;
pub const PERMISSION_DENY: i32 = 2;

pub const ON_ENVIRONMENT: u128 = 0x4e8a3389_c9d8_4bd2_b6b5_124fee6cc14d;
pub const ON_CONTROLLER: u128 = 0x6c4819f3_c9b7_4260_8127_c9f5bde7f68c;
pub const ON_PERMISSION: u128 = 0x15e1c6a3_c72a_4df3_91d7_d097fbec6bfd;
pub const ON_NEW_WINDOW: u128 = 0xd4c185fe_c81c_4989_97af_2d3fa7ab5651;
pub const ON_KEY: u128 = 0xb29c7e28_fa79_41a8_8e44_65811c76dcb2;
pub const ON_SOURCE: u128 = 0x3c067f9f_5388_4772_8b48_79f7ef1ab37c;
pub const ON_NAVIGATION: u128 = 0x9adbe429_f36d_432b_9ddc_f8881fbd76e3;
pub const ON_FAILURE: u128 = 0x79e0aea4_990b_42d9_aa1d_0fcc2e5bc7f1;
pub const ON_TITLE: u128 = 0xf5f2b923_953e_4042_9f95_f3a118e1afd4;
pub const ON_SUSPENDED: u128 = 0x00f206a7_9d17_4605_91f6_4e8e4de192e3;
pub const ON_EXTENSION_ADDED: u128 = 0xdf1aab27_82b9_4ab6_aae8_017a49398c14;
pub const ON_EXTENSIONS: u128 = 0xfce16a1c_f107_4601_8b75_fc4940ae25d0;
pub const ON_EXTENSION_REMOVED: u128 = 0x8e41909a_9b18_4bb1_8cdf_930f467a50be;

/// Calls a method that gives an object.
pub fn out<T: Interface>(call: impl FnOnce(Out) -> Result<()>) -> Result<T> {
    let mut object = std::ptr::null_mut();
    call(&mut object)?;
    if object.is_null() {
        return Err(E_POINTER.into());
    }
    // SAFETY: on success the method gave one reference to the interface it is declared with.
    Ok(unsafe { T::from_raw(object) })
}

/// Calls a method that gives a text. Empty when it fails.
pub fn text(call: impl FnOnce(*mut PWSTR) -> Result<()>) -> String {
    let mut text = PWSTR::null();
    if call(&mut text).is_err() || text.is_null() {
        return String::new();
    }
    // SAFETY: WebView2 gives a text that ends with a zero, to free this way.
    unsafe {
        let copy = String::from_utf16_lossy(text.as_wide());
        CoTaskMemFree(Some(text.0 as _));
        copy
    }
}

/// Calls a method that gives a number.
pub fn number<T: Default>(call: impl FnOnce(*mut T) -> Result<()>) -> Result<T> {
    let mut value = T::default();
    call(&mut value)?;
    Ok(value)
}

type Run = Box<dyn Fn(*mut c_void, *mut c_void)>;

/// The object behind every callback: they differ only by their identifier. Used on one thread.
#[repr(C)]
struct Handler {
    table: &'static HandlerTable,
    refs: Cell<u32>,
    iid: GUID,
    run: Run,
}

#[repr(C)]
struct HandlerTable {
    query: unsafe extern "system" fn(*mut Handler, *const GUID, Out) -> HRESULT,
    add_ref: unsafe extern "system" fn(*mut Handler) -> u32,
    release: unsafe extern "system" fn(*mut Handler) -> u32,
    invoke: unsafe extern "system" fn(*mut Handler, *mut c_void, *mut c_void) -> HRESULT,
}

static HANDLER: HandlerTable = {
    unsafe extern "system" fn query(this: *mut Handler, iid: *const GUID, out: Out) -> HRESULT {
        unsafe {
            let known = *iid == (*this).iid || *iid == IUnknown::IID;
            *out = if known {
                add_ref(this);
                this.cast()
            } else {
                std::ptr::null_mut()
            };
            if known { S_OK } else { E_NOINTERFACE }
        }
    }
    unsafe extern "system" fn add_ref(this: *mut Handler) -> u32 {
        let refs = unsafe { &(*this).refs };
        refs.set(refs.get() + 1);
        refs.get()
    }
    unsafe extern "system" fn release(this: *mut Handler) -> u32 {
        let refs = unsafe { &(*this).refs };
        let left = refs.get() - 1;
        refs.set(left);
        if left == 0 {
            drop(unsafe { Box::from_raw(this) });
        }
        left
    }
    unsafe extern "system" fn invoke(
        this: *mut Handler,
        a: *mut c_void,
        b: *mut c_void,
    ) -> HRESULT {
        unsafe { ((*this).run)(a, b) };
        S_OK
    }
    HandlerTable {
        query,
        add_ref,
        release,
        invoke,
    }
};

/// A callback, to give with `as_raw`. `run` gets both arguments as they are in a register: a
/// result code reads back with `code`. A callback with one argument leaves the second undefined.
pub fn handler(iid: u128, run: impl Fn(*mut c_void, *mut c_void) + 'static) -> IUnknown {
    let object = Box::into_raw(Box::new(Handler {
        table: &HANDLER,
        refs: Cell::new(1),
        iid: GUID::from_u128(iid),
        run: Box::new(run),
    }));
    // SAFETY: the object begins with a table that begins as the one of IUnknown.
    unsafe { IUnknown::from_raw(object.cast()) }
}

/// A callback that gets the object an operation made.
pub fn done<T: Interface>(iid: u128, run: impl Fn(Result<T>) + 'static) -> IUnknown {
    handler(iid, move |result, object| {
        // SAFETY: with a success, the second argument is an object of the declared interface.
        run(code(result).and_then(|_| {
            unsafe { T::from_raw_borrowed(&object) }
                .cloned()
                .ok_or_else(|| E_POINTER.into())
        }))
    })
}

pub fn code(argument: *mut c_void) -> Result<()> {
    HRESULT(argument as usize as i32).ok()
}

// The table of the options, in the order of WebView2.h.
#[interface("2fde08a8-1e9a-4766-8c05-95a9ceb9d1c5")]
unsafe trait IOptions: IUnknown {
    fn arguments(&self, value: *mut PWSTR) -> HRESULT;
    fn set_arguments(&self, value: PCWSTR) -> HRESULT;
    fn language(&self, value: *mut PWSTR) -> HRESULT;
    fn set_language(&self, value: PCWSTR) -> HRESULT;
    fn version(&self, value: *mut PWSTR) -> HRESULT;
    fn set_version(&self, value: PCWSTR) -> HRESULT;
    fn single_sign_on(&self, value: *mut BOOL) -> HRESULT;
    fn set_single_sign_on(&self, value: BOOL) -> HRESULT;
}

#[interface("57d29cc3-c84f-42a0-b0e2-effbd5e179de")]
unsafe trait IOptions6: IUnknown {
    fn extensions(&self, value: *mut BOOL) -> HRESULT;
    fn set_extensions(&self, value: BOOL) -> HRESULT;
}

#[implement(IOptions, IOptions6)]
struct EnvironmentOptions;

fn give(value: *mut PWSTR, text: PCWSTR) -> HRESULT {
    match unsafe { SHStrDupW(text) } {
        Ok(copy) => {
            unsafe { *value = copy };
            S_OK
        }
        Err(e) => e.code(),
    }
}

impl IOptions_Impl for EnvironmentOptions_Impl {
    unsafe fn arguments(&self, value: *mut PWSTR) -> HRESULT {
        give(value, w!(""))
    }
    unsafe fn set_arguments(&self, _: PCWSTR) -> HRESULT {
        E_NOTIMPL
    }
    unsafe fn language(&self, value: *mut PWSTR) -> HRESULT {
        give(value, w!(""))
    }
    unsafe fn set_language(&self, _: PCWSTR) -> HRESULT {
        E_NOTIMPL
    }
    /// The first runtime with all that is declared above. An older one refuses to start.
    unsafe fn version(&self, value: *mut PWSTR) -> HRESULT {
        give(value, w!("120.0.2210.55"))
    }
    unsafe fn set_version(&self, _: PCWSTR) -> HRESULT {
        E_NOTIMPL
    }
    unsafe fn single_sign_on(&self, value: *mut BOOL) -> HRESULT {
        unsafe { *value = false.into() };
        S_OK
    }
    unsafe fn set_single_sign_on(&self, _: BOOL) -> HRESULT {
        E_NOTIMPL
    }
}

impl IOptions6_Impl for EnvironmentOptions_Impl {
    unsafe fn extensions(&self, value: *mut BOOL) -> HRESULT {
        unsafe { *value = true.into() };
        S_OK
    }
    unsafe fn set_extensions(&self, _: BOOL) -> HRESULT {
        E_NOTIMPL
    }
}

/// The client library of the Evergreen runtime, installed for the PC or for the user.
fn runtime() -> Option<PathBuf> {
    let arch = if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "x64"
    };
    [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER]
        .into_iter()
        .find_map(|root| {
            let mut buffer = [0u16; 1024];
            let mut size = size_of_val(&buffer) as u32;
            let key = w!(
                r"SOFTWARE\Microsoft\EdgeUpdate\ClientState\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"
            );
            unsafe {
                RegGetValueW(
                    root,
                    key,
                    w!("EBWebView"),
                    RRF_RT_REG_SZ | RRF_SUBKEY_WOW6432KEY,
                    None,
                    Some(buffer.as_mut_ptr().cast()),
                    Some(&mut size),
                )
            }
            .ok()
            .ok()?;
            let end = buffer.iter().position(|c| *c == 0)?;
            let folder = PathBuf::from(String::from_utf16(&buffer[..end]).ok()?);
            let library = folder
                .join("EBWebView")
                .join(arch)
                .join("EmbeddedBrowserWebView.dll");
            (library.is_absolute() && library.is_file()).then_some(library)
        })
}

/// Starts the runtime with its files in `folder`. `ready` runs later on this thread, which must be
/// single-threaded for COM and handle messages. `ERROR_FILE_NOT_FOUND`: there is no runtime.
// shortcut: the library stays loaded after the drawer closes, a few MB without any process; free
// it with DllCanUnloadNow if that ever counts
pub fn start(folder: &Path, ready: impl Fn(Result<Environment>) + 'static) -> Result<()> {
    type Create = unsafe extern "system" fn(bool, i32, PCWSTR, *mut c_void, *mut c_void) -> HRESULT;
    const INSTALLED: i32 = 0;
    let library = runtime().ok_or_else(|| ERROR_FILE_NOT_FOUND.to_hresult())?;
    let options: IOptions = EnvironmentOptions.into();
    let ready = done(ON_ENVIRONMENT, ready);
    unsafe {
        let library = LoadLibraryW(&HSTRING::from(library.as_path()))?;
        let create = GetProcAddress(library, s!("CreateWebViewEnvironmentWithOptionsInternal"))
            .ok_or_else(|| ERROR_PROC_NOT_FOUND.to_hresult())?;
        // SAFETY: the signature that the loader of Microsoft uses, unchanged since 2020.
        let create = std::mem::transmute::<unsafe extern "system" fn() -> isize, Create>(create);
        let folder = HSTRING::from(folder);
        create(
            true,
            INSTALLED,
            PCWSTR(folder.as_ptr()),
            options.as_raw(),
            ready.as_raw(),
        )
        .ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::rc::Rc;

    com! {
        Callback 0x15e1c6a3_c72a_4df3_91d7_d097fbec6bfd {
            3 invoke(a: *mut c_void, b: *mut c_void);
        }
        Options6 0x57d29cc3_c84f_42a0_b0e2_effbd5e179de {
            3 extensions(on: *mut BOOL);
        }
    }

    #[test]
    fn a_callback_is_called_through_its_table_and_freed() {
        let seen = Rc::new(Cell::new(0));
        let theirs = seen.clone();
        let made = handler(ON_PERMISSION, move |result, b| {
            assert_eq!(code(result), Err(E_ACCESSDENIED.into()));
            theirs.set(b as usize);
        });
        assert!(made.cast::<Core>().is_err());
        let callback: Callback = made.cast().unwrap();
        drop(made);
        let denied = E_ACCESSDENIED.0 as u32 as usize as *mut c_void;
        unsafe { callback.invoke(denied, 7 as _).unwrap() };
        assert_eq!(seen.get(), 7);
        drop(callback);
        assert_eq!(Rc::strong_count(&seen), 1);
    }

    #[test]
    fn options_allow_extensions() {
        let options: IOptions = EnvironmentOptions.into();
        let options: Options6 = options.cast().unwrap();
        assert!(
            number(|o| unsafe { options.extensions(o) })
                .unwrap()
                .as_bool()
        );
    }
}
