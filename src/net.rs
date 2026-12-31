//! HTTP requests through Windows, which brings TLS and the proxy of the user.
//! Blocking: only call it from the thread of a module, never from the interface.

/// Percent-encodes a value for a path or a query.
pub fn encode(value: &str) -> String {
    let mut out = String::new();
    for b in value.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char);
        } else {
            out += &format!("%{b:02X}");
        }
    }
    out
}

#[cfg(windows)]
pub use win::*;

#[cfg(windows)]
mod win {
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::E_ABORT;
    use windows::Win32::Networking::WinHttp::*;
    use windows::core::{Error, HSTRING, PCWSTR, PWSTR, Result, w};

    const MAX_BODY: usize = 4 << 20;
    /// WinHTTP limits each step, not the whole: a server that drips bytes would hold the thread.
    const MAX_TIME: Duration = Duration::from_secs(20);
    const MAX_DOWNLOAD: Duration = Duration::from_secs(600);

    pub struct Response {
        pub status: u32,
        /// Seconds the server asks to wait.
        pub retry_after: Option<u32>,
        pub body: Vec<u8>,
    }

    struct Handle(*mut c_void);

    impl Handle {
        fn new(raw: *mut c_void) -> Result<Handle> {
            if raw.is_null() {
                Err(Error::from_thread())
            } else {
                Ok(Handle(raw))
            }
        }
    }

    impl Drop for Handle {
        fn drop(&mut self) {
            let _ = unsafe { WinHttpCloseHandle(self.0) };
        }
    }

    pub fn get(url: &str, wanted: &dyn Fn() -> bool) -> Result<Response> {
        request("GET", url, "", &[], wanted)
    }

    /// How fast an address sends: the bytes received and the time they took from the first ones.
    /// Stops after `most` bytes or `time`, and keeps nothing.
    pub fn measure(
        url: &str,
        most: u64,
        time: Duration,
        wanted: &dyn Fn() -> bool,
    ) -> Result<(u32, u64, Duration)> {
        let (mut begun, mut bytes, mut took) = (None, 0, Duration::ZERO);
        let (status, _) = exchange("GET", url, "", &[], &mut |chunk| {
            // The first ones only start the clock.
            match begun {
                None => begun = Some(Instant::now()),
                Some(begun) => {
                    bytes += chunk.len() as u64;
                    took = begun.elapsed();
                }
            }
            if !wanted() {
                return Err(E_ABORT.into());
            }
            Ok(bytes < most && took < time)
        })?;
        Ok((status, bytes, took))
    }

    /// `headers` are lines "Name: value" separated by \r\n: never put unchecked text in them.
    /// Gives up, with an error, once `wanted` returns false. Any status is an `Ok`.
    pub fn request(
        method: &str,
        url: &str,
        headers: &str,
        body: &[u8],
        wanted: &dyn Fn() -> bool,
    ) -> Result<Response> {
        fetch(method, url, headers, body, (MAX_BODY, MAX_TIME), wanted)
    }

    /// As `get`, for a file of at most `most` bytes.
    pub fn download(url: &str, most: usize, wanted: &dyn Fn() -> bool) -> Result<Response> {
        fetch("GET", url, "", &[], (most, MAX_DOWNLOAD), wanted)
    }

    fn fetch(
        method: &str,
        url: &str,
        headers: &str,
        body: &[u8],
        (most, time): (usize, Duration),
        wanted: &dyn Fn() -> bool,
    ) -> Result<Response> {
        let begun = Instant::now();
        let mut whole = Vec::new();
        let (status, retry_after) = exchange(method, url, headers, body, &mut |chunk| {
            whole.extend_from_slice(chunk);
            if whole.len() > most || begun.elapsed() > time || !wanted() {
                return Err(E_ABORT.into());
            }
            Ok(true)
        })?;
        Ok(Response {
            status,
            retry_after,
            body: whole,
        })
    }

    /// Gives each part of the body to `each`, which says whether to go on. Returns the status, and
    /// the seconds the server asks to wait.
    fn exchange(
        method: &str,
        url: &str,
        headers: &str,
        body: &[u8],
        each: &mut dyn FnMut(&[u8]) -> Result<bool>,
    ) -> Result<(u32, Option<u32>)> {
        let url: Vec<u16> = url.encode_utf16().collect();
        let mut parts = URL_COMPONENTS {
            dwStructSize: size_of::<URL_COMPONENTS>() as u32,
            dwHostNameLength: u32::MAX,
            dwUrlPathLength: u32::MAX,
            dwExtraInfoLength: u32::MAX,
            ..Default::default()
        };
        // SAFETY: every handle outlives its uses, and each buffer is as long as announced.
        unsafe {
            WinHttpCrackUrl(&url, 0, &mut parts)?;
            let part = |p: PWSTR, n: u32| match p.is_null() {
                true => HSTRING::new(),
                false => HSTRING::from_wide(std::slice::from_raw_parts(p.0, n as usize)),
            };
            let host = part(parts.lpszHostName, parts.dwHostNameLength);
            // The path is followed by the query in the same text.
            let path = part(
                parts.lpszUrlPath,
                parts.dwUrlPathLength + parts.dwExtraInfoLength,
            );
            let session = Handle::new(WinHttpOpen(
                w!("orbit"),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                PCWSTR::null(),
                PCWSTR::null(),
                0,
            ))?;
            WinHttpSetTimeouts(session.0, 5_000, 5_000, 5_000, 10_000)?;
            let connection = Handle::new(WinHttpConnect(session.0, &host, parts.nPort, 0))?;
            let request = Handle::new(WinHttpOpenRequest(
                connection.0,
                &HSTRING::from(method),
                &path,
                PCWSTR::null(),
                PCWSTR::null(),
                null(),
                if parts.nScheme == WINHTTP_INTERNET_SCHEME_HTTPS {
                    WINHTTP_FLAG_SECURE
                } else {
                    WINHTTP_OPEN_REQUEST_FLAGS(0)
                },
            ))?;
            let headers: Vec<u16> = headers.encode_utf16().collect();
            WinHttpSendRequest(
                request.0,
                (!headers.is_empty()).then_some(&headers[..]),
                (!body.is_empty()).then_some(body.as_ptr().cast()),
                body.len() as u32,
                body.len() as u32,
                0,
            )?;
            WinHttpReceiveResponse(request.0, null_mut())?;
            let said = (
                number_header(&request, WINHTTP_QUERY_STATUS_CODE)?,
                number_header(&request, WINHTTP_QUERY_RETRY_AFTER).ok(),
            );
            let mut chunk = [0u8; 8192];
            loop {
                let mut read = 0;
                let room = chunk.len() as u32;
                WinHttpReadData(request.0, chunk.as_mut_ptr().cast(), room, &mut read)?;
                if read == 0 || !each(&chunk[..read as usize])? {
                    return Ok(said);
                }
            }
        }
    }

    unsafe fn number_header(request: &Handle, header: u32) -> Result<u32> {
        let mut value = 0u32;
        let mut size = size_of::<u32>() as u32;
        unsafe {
            WinHttpQueryHeaders(
                request.0,
                header | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some((&raw mut value).cast()),
                &mut size,
                null_mut(),
            )?;
        }
        Ok(value)
    }
}
