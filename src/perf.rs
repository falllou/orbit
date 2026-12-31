//! Frames of a game and load of the PC. Nothing is injected in the game and no driver is used:
//! frames come from the events that Windows itself writes at each `Present`.

use std::collections::VecDeque;

/// Windows counts event times in units of 100 ns.
const SECOND: i64 = 10_000_000;
/// The average and the slow frames are taken over this long.
const WINDOW: i64 = 30 * SECOND;
/// Events come in batches, up to about one second late: later than this, the game shows nothing.
const STALE: i64 = 3 * SECOND;
/// More than 1000 frames per second for the whole window.
const MAX_FRAMES: usize = 32_768;

/// Who reported a frame, best first. One frame is often reported by several.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Source {
    Dxgi,
    D3d9,
    /// The graphics kernel also sees OpenGL and Vulkan.
    Kernel,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stats {
    /// Over the last second.
    pub fps: f32,
    pub average: f32,
    /// Rate during the slowest 1 % of the frames.
    pub low: f32,
}

// shortcut: a game that presents in two windows at once gets the sum, tell swap chains apart if seen
#[derive(Default)]
pub struct Frames([VecDeque<i64>; 3]);

impl Frames {
    pub fn add(&mut self, source: Source, time: i64) {
        let times = &mut self.0[source as usize];
        if times.back().is_some_and(|last| time <= *last) {
            return;
        }
        times.push_back(time);
        while times.len() > MAX_FRAMES || times.front().is_some_and(|t| time - t > WINDOW) {
            times.pop_front();
        }
    }

    /// The first source, unless another one sees far more frames.
    fn best(&self) -> &VecDeque<i64> {
        let most = self.0.iter().map(VecDeque::len).max().unwrap_or(0);
        let good = self.0.iter().find(|t| t.len() * 2 >= most);
        good.unwrap_or(&self.0[0])
    }

    /// `None` while nothing is shown. `now` is in the unit of `add`.
    pub fn stats(&self, now: i64) -> Option<Stats> {
        let times = self.best();
        let newest = *times.back()?;
        if now - newest > STALE {
            return None;
        }
        let mut lengths = lengths(times);
        // At least the last frame, however long it took.
        let recent = times.iter().rev().skip(1);
        let recent = recent.take_while(|t| newest - **t <= SECOND).count().max(1);
        let last = lengths.get(lengths.len().checked_sub(recent)?..)?;
        let fps = rate(last);
        let average = rate(&lengths);
        lengths.sort_unstable_by(|a, b| b.cmp(a));
        let low = rate(&lengths[..(lengths.len() / 100).max(1)]);
        Some(Stats { fps, average, low })
    }

    /// Length of the last `count` frames in milliseconds, oldest first.
    pub fn graph(&self, count: usize) -> Vec<f32> {
        let lengths = lengths(self.best());
        let skip = lengths.len().saturating_sub(count);
        let ms = |l: &i64| *l as f32 / 10_000.0;
        lengths[skip..].iter().map(ms).collect()
    }
}

fn lengths(times: &VecDeque<i64>) -> Vec<i64> {
    times
        .iter()
        .zip(times.iter().skip(1))
        .map(|(a, b)| b - a)
        .collect()
}

/// Lengths are never zero and there is at least one.
fn rate(lengths: &[i64]) -> f32 {
    lengths.len() as f32 * SECOND as f32 / lengths.iter().sum::<i64>() as f32
}

/// What a second of the PC looked like. `None` when unknown.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Load {
    pub cpu: Option<f32>,
    pub gpu: Option<f32>,
    pub ram: Option<f32>,
    /// Bytes per second.
    pub down: Option<f64>,
    pub up: Option<f64>,
    /// In °C, of the graphics card that works the most.
    pub gpu_heat: Option<f32>,
    /// In °C, of the hottest zone the firmware declares. It is not the processor itself.
    pub zone_heat: Option<f32>,
}

/// Percent of the time spent out of idle. Times are idle and total.
pub fn cpu_load(before: (u64, u64), now: (u64, u64)) -> Option<f32> {
    let idle = now.0.checked_sub(before.0)?;
    let total = now.1.checked_sub(before.1).filter(|t| *t > 0)?;
    Some((100.0 - 100.0 * idle as f32 / total as f32).clamp(0.0, 100.0))
}

/// Percents of "0,3", "0,10" and "1,0": the group of a processor, then its place there. The totals
/// have a name of their own.
fn in_order(counters: Vec<(String, f64)>) -> Vec<f32> {
    let place = |(name, load): (String, f64)| {
        let (group, place) = name.split_once(',')?;
        let place: (u32, u32) = (group.parse().ok()?, place.parse().ok()?);
        Some((place, load.clamp(0.0, 100.0) as f32))
    };
    let mut all: Vec<_> = counters.into_iter().filter_map(place).collect();
    all.sort_by_key(|c| c.0);
    all.into_iter().map(|c| c.1).collect()
}

/// Load of the busiest engine and the adapter it belongs to (high and low part of its LUID).
/// Windows names each counter `pid_1_luid_0x0_0xC2A5_phys_0_eng_0_engtype_3D`.
fn busiest_engine(counters: &[(String, f64)]) -> Option<(f32, (u32, u32))> {
    let mut engines: Vec<(&str, f64)> = Vec::new();
    for (name, load) in counters {
        let Some(engine) = name.find("luid_").map(|at| &name[at..]) else {
            continue;
        };
        // Each process has its own share of an engine.
        match engines.iter_mut().find(|(e, _)| *e == engine) {
            Some((_, sum)) => *sum += load,
            None => engines.push((engine, *load)),
        }
    }
    let (name, load) = engines.into_iter().max_by(|a, b| a.1.total_cmp(&b.1))?;
    let mut parts = name.split('_').skip(1);
    let mut hex = || u32::from_str_radix(parts.next()?.strip_prefix("0x")?, 16).ok();
    Some((load.clamp(0.0, 100.0) as f32, (hex()?, hex()?)))
}

/// Tenths of a kelvin to °C. Some firmwares declare a zone they never measure.
fn zone_heat(tenths: f64) -> Option<f32> {
    let celsius = tenths as f32 / 10.0 - 273.15;
    (1.0..125.0).contains(&celsius).then_some(celsius)
}

#[cfg(windows)]
pub use win::*;

#[cfg(windows)]
mod win {
    use super::*;
    use std::ffi::c_void;
    use std::mem::offset_of;
    use std::sync::{Arc, Mutex};
    use std::thread::JoinHandle;
    use windows::Wdk::Graphics::Direct3D::*;
    use windows::Win32::Foundation::*;
    use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
    use windows::Win32::System::Diagnostics::Etw::*;
    use windows::Win32::System::Performance::*;
    use windows::Win32::System::SystemInformation::*;
    use windows::Win32::System::Threading::*;
    use windows::Win32::UI::Shell::*;
    use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;
    use windows::core::{Error, GUID, HSTRING, Owned, PCWSTR, PWSTR, Result, w};

    const SESSION: PCWSTR = w!("orbit-frames");
    const DXGI: GUID = GUID::from_u128(0xca11c036_0102_4a2d_a6ad_f03cfed5d3c9);
    const D3D9: GUID = GUID::from_u128(0x783aca0a_790e_4d7f_8451_aa850511c6b9);
    const KERNEL: GUID = GUID::from_u128(0x802ec45a_1e99_4b83_9920_87c98277ba9d);
    /// Provider, keywords, and the events that mark one frame.
    const PROVIDERS: [(GUID, u64, [u16; 2]); 3] = [
        (DXGI, 0x2, [42, 55]),
        (D3D9, 0x2, [1, 1]),
        (KERNEL, 0x800_0000, [184, 184]),
    ];
    const DXGI_PRESENT_TEST: u32 = 1;
    /// INVALID_PROCESSTRACE_HANDLE.
    const NO_TRACE: PROCESSTRACE_HANDLE = PROCESSTRACE_HANDLE { Value: u64::MAX };

    /// Windows writes the name of the session after the properties.
    #[repr(C)]
    struct Properties {
        base: EVENT_TRACE_PROPERTIES,
        name: [u16; 64],
    }

    fn properties() -> Properties {
        let mut p = Properties {
            base: EVENT_TRACE_PROPERTIES::default(),
            name: [0; 64],
        };
        p.base.Wnode.BufferSize = size_of::<Properties>() as u32;
        p.base.Wnode.Flags = WNODE_FLAG_TRACED_GUID;
        // The precise clock: the default one may only tick every 16 ms.
        p.base.Wnode.ClientContext = 1;
        p.base.LogFileMode = EVENT_TRACE_REAL_TIME_MODE;
        p.base.BufferSize = 64;
        p.base.FlushTimer = 1;
        p.base.LoggerNameOffset = offset_of!(Properties, name) as u32;
        p
    }

    /// Ends the session a crash left behind: Windows keeps it until the next restart otherwise.
    /// Does nothing when there is none.
    pub fn clean() {
        let mut p = properties();
        let stop = EVENT_TRACE_CONTROL_STOP;
        let none = CONTROLTRACE_HANDLE::default();
        let _ = unsafe { ControlTraceW(none, SESSION, &mut p.base, stop) };
    }

    struct Sink {
        pid: u32,
        frames: Mutex<Frames>,
    }

    /// Listens to the frames of one process until it is dropped.
    pub struct Trace {
        session: CONTROLTRACE_HANDLE,
        consumer: PROCESSTRACE_HANDLE,
        /// Windows holds a pointer to it as long as the thread runs.
        sink: Arc<Sink>,
        thread: Option<JoinHandle<()>>,
    }

    impl Trace {
        /// Fails with `ERROR_ACCESS_DENIED` when the user may not listen, see `allow_frames`.
        pub fn start(pid: u32) -> Result<Trace> {
            let mut session = CONTROLTRACE_HANDLE::default();
            let mut open = || unsafe {
                // Windows changes the properties: they cannot serve twice.
                StartTraceW(&mut session, SESSION, &mut properties().base)
            };
            let mut status = open();
            if status == ERROR_ALREADY_EXISTS {
                clean();
                status = open();
            }
            status.ok()?;
            // From here on, dropping it stops the session.
            let mut trace = Trace {
                session,
                consumer: NO_TRACE,
                sink: Arc::new(Sink {
                    pid,
                    frames: Mutex::default(),
                }),
                thread: None,
            };
            for (provider, keywords, events) in PROVIDERS {
                let status = enable(session, &provider, keywords, events);
                // The others still count most games.
                if provider == DXGI {
                    status.ok()?;
                } else if status.is_err() {
                    crate::log(&format!("frames: provider refused, error {}", status.0));
                }
            }
            let mut name = [0; 64];
            // SAFETY: a constant that ends with a zero.
            let session_name = unsafe { SESSION.as_wide() };
            name[..session_name.len()].copy_from_slice(session_name);
            let mut log = EVENT_TRACE_LOGFILEW {
                LoggerName: PWSTR(name.as_mut_ptr()),
                Context: Arc::as_ptr(&trace.sink).cast_mut().cast(),
                ..Default::default()
            };
            log.Anonymous1.ProcessTraceMode =
                PROCESS_TRACE_MODE_REAL_TIME | PROCESS_TRACE_MODE_EVENT_RECORD;
            log.Anonymous2.EventRecordCallback = Some(on_event);
            let consumer = unsafe { OpenTraceW(&mut log) };
            if consumer == NO_TRACE {
                return Err(Error::from_thread());
            }
            trace.consumer = consumer;
            trace.thread = Some(std::thread::Builder::new().spawn(move || {
                // Returns once the session ends.
                let _ = unsafe { ProcessTrace(&[consumer], None, None) };
            })?);
            Ok(trace)
        }

        /// The rates, and the length of the last `count` frames.
        pub fn read(&self, count: usize) -> (Option<Stats>, Vec<f32>) {
            let now = unsafe { GetSystemTimePreciseAsFileTime() };
            let now = (now.dwHighDateTime as i64) << 32 | now.dwLowDateTime as i64;
            let frames = self.sink.frames.lock().unwrap();
            (frames.stats(now), frames.graph(count))
        }
    }

    impl Drop for Trace {
        fn drop(&mut self) {
            unsafe {
                let stop = EVENT_TRACE_CONTROL_STOP;
                let _ = ControlTraceW(self.session, None, &mut properties().base, stop);
                if self.consumer != NO_TRACE {
                    let _ = CloseTrace(self.consumer);
                }
            }
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }

    fn enable(
        session: CONTROLTRACE_HANDLE,
        provider: &GUID,
        keywords: u64,
        events: [u16; 2],
    ) -> WIN32_ERROR {
        /// EVENT_FILTER_EVENT_ID, whose list is longer than its declaration.
        #[repr(C)]
        struct Only {
            keep: u8,
            reserved: u8,
            count: u16,
            events: [u16; 2],
        }
        let only = Only {
            keep: 1,
            reserved: 0,
            count: if events[0] == events[1] { 1 } else { 2 },
            events,
        };
        let mut filter = EVENT_FILTER_DESCRIPTOR {
            Ptr: &raw const only as u64,
            Size: size_of::<Only>() as u32,
            Type: EVENT_FILTER_TYPE_EVENT_ID,
        };
        let parameters = ENABLE_TRACE_PARAMETERS {
            Version: ENABLE_TRACE_PARAMETERS_VERSION_2,
            EnableFilterDesc: &mut filter,
            FilterDescCount: 1,
            ..Default::default()
        };
        unsafe {
            EnableTraceEx2(
                session,
                provider,
                EVENT_CONTROL_CODE_ENABLE_PROVIDER.0,
                TRACE_LEVEL_INFORMATION as u8,
                keywords,
                0,
                0,
                Some(&parameters),
            )
        }
    }

    unsafe extern "system" fn on_event(record: *mut EVENT_RECORD) {
        // SAFETY: Windows gives a valid record, and `Trace` keeps the sink alive.
        let (record, sink) = unsafe { (&*record, &*(*record).UserContext.cast::<Sink>()) };
        let header = &record.EventHeader;
        if header.ProcessId != sink.pid {
            return;
        }
        let known = PROVIDERS.iter().position(|(id, _, events)| {
            *id == header.ProviderId && events.contains(&header.EventDescriptor.Id)
        });
        let source = match known {
            Some(0) => Source::Dxgi,
            Some(1) => Source::D3d9,
            Some(_) => Source::Kernel,
            None => return,
        };
        // The swap chain comes first, then the flags.
        let is_32_bit = header.Flags as u32 & EVENT_HEADER_FLAG_32_BIT_HEADER != 0;
        let at = if is_32_bit { 4 } else { 8 };
        if source == Source::Dxgi && record.UserDataLength as usize >= at + 4 {
            let flags = unsafe { record.UserData.byte_add(at).cast::<u32>().read_unaligned() };
            // Asks if the window is visible, and shows nothing.
            if flags & DXGI_PRESENT_TEST != 0 {
                return;
            }
        }
        sink.frames.lock().unwrap().add(source, header.TimeStamp);
    }

    /// Adds the user to the group "Performance Log Users", which may listen to frames without
    /// being administrator. Only call it when the user asks: Windows then shows its own consent
    /// prompt. Blocks until the end, and says if it was done. It counts from the next sign-in.
    pub fn allow_frames() -> Result<bool> {
        let sid = user_sid()?;
        // By identifier, because the group has another name in each language.
        as_administrator(&format!(
            "try {{ Add-LocalGroupMember -SID 'S-1-5-32-559' -Member '{sid}' -ErrorAction Stop }} \
             catch {{ if ($_.FullyQualifiedErrorId -notlike 'MemberExists*') {{ exit 1 }} }}"
        ))
    }

    /// Runs commands of PowerShell, without a double quote in them, once the user agreed in the
    /// prompt of Windows. Blocks until the end. `false`: refused, or failed.
    pub fn as_administrator(commands: &str) -> Result<bool> {
        let folder = unsafe {
            let mut path = [0; MAX_PATH as usize];
            let len = GetSystemDirectoryW(Some(&mut path)) as usize;
            String::from_utf16_lossy(path.get(..len).unwrap_or_default())
        };
        let file = HSTRING::from(format!(r"{folder}\WindowsPowerShell\v1.0\powershell.exe"));
        let parameters = HSTRING::from(format!(
            "-NoProfile -NonInteractive -Command \"{commands}\""
        ));
        let mut info = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS,
            lpVerb: w!("runas"),
            lpFile: PCWSTR(file.as_ptr()),
            lpParameters: PCWSTR(parameters.as_ptr()),
            nShow: SW_HIDE.0,
            ..Default::default()
        };
        unsafe {
            if let Err(e) = ShellExecuteExW(&mut info) {
                let refused = e.code() == ERROR_CANCELLED.to_hresult();
                return if refused { Ok(false) } else { Err(e) };
            }
            let process = Owned::new(info.hProcess);
            WaitForSingleObject(*process, INFINITE);
            let mut code = 1;
            GetExitCodeProcess(*process, &mut code)?;
            Ok(code == 0)
        }
    }

    pub fn user_sid() -> Result<String> {
        unsafe {
            let mut token = HANDLE::default();
            OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)?;
            let token = Owned::new(token);
            // u64 for the alignment of TOKEN_USER, which its identifier follows.
            let mut buf = [0u64; 32];
            let (out, room) = (buf.as_mut_ptr().cast(), size_of_val(&buf) as u32);
            GetTokenInformation(*token, TokenUser, Some(out), room, &mut 0)?;
            let user = &*buf.as_ptr().cast::<TOKEN_USER>();
            let mut text = PWSTR::null();
            ConvertSidToStringSidW(user.User.Sid, &mut text)?;
            let sid = text.to_string();
            LocalFree(Some(HLOCAL(text.0.cast())));
            Ok(sid?)
        }
    }

    /// Which costly counters to read.
    #[derive(Clone, Copy, Default)]
    pub struct Wanted {
        pub gpu: bool,
        pub heat: bool,
        pub network: bool,
        pub cores: bool,
    }

    /// Reads the load since its previous reading.
    pub struct Sampler {
        query: PDH_HQUERY,
        gpu: Option<PDH_HCOUNTER>,
        heat: Option<PDH_HCOUNTER>,
        down: Option<PDH_HCOUNTER>,
        up: Option<PDH_HCOUNTER>,
        cores: Option<PDH_HCOUNTER>,
        /// Turns per minute of the busiest graphics card.
        fan: Option<u32>,
        wanted: Wanted,
        times: Option<(u64, u64)>,
    }

    impl Sampler {
        pub fn new(wanted: Wanted) -> Result<Sampler> {
            let mut query = PDH_HQUERY::default();
            let status = unsafe { PdhOpenQueryW(None, 0, &mut query) };
            if status != 0 {
                return Err(WIN32_ERROR(status).into());
            }
            // English names work in every language. A PC without the counter just lacks the value.
            let counter = |on: bool, path: PCWSTR| {
                let mut counter = PDH_HCOUNTER::default();
                let added =
                    on && unsafe { PdhAddEnglishCounterW(query, path, 0, &mut counter) == 0 };
                added.then_some(counter)
            };
            let Wanted {
                gpu,
                heat,
                network,
                cores,
            } = wanted;
            Ok(Sampler {
                query,
                // The temperature is the one of the busiest card.
                gpu: counter(gpu || heat, w!(r"\GPU Engine(*)\Utilization Percentage")),
                heat: counter(
                    heat,
                    w!(r"\Thermal Zone Information(*)\High Precision Temperature"),
                ),
                down: counter(network, w!(r"\Network Interface(*)\Bytes Received/sec")),
                up: counter(network, w!(r"\Network Interface(*)\Bytes Sent/sec")),
                cores: counter(cores, w!(r"\Processor Information(*)\% Processor Time")),
                fan: None,
                wanted,
                times: None,
            })
        }

        /// Rates are unknown the first time.
        pub fn read(&mut self) -> Load {
            unsafe { PdhCollectQueryData(self.query) };
            let times = system_times();
            let before = std::mem::replace(&mut self.times, times);
            let engine = busiest_engine(&values(self.gpu));
            // A tunnel repeats what the real card carries: the busiest one is the true rate.
            let most = |counter| {
                let all = values(counter).into_iter().map(|(_, v)| v);
                all.max_by(f64::total_cmp)
            };
            let zones = values(self.heat).into_iter();
            let health = engine
                .filter(|_| self.wanted.heat)
                .map(|(_, luid)| adapter_health(luid));
            let (gpu_heat, fan) = health.unwrap_or_default();
            self.fan = fan;
            Load {
                cpu: before.zip(times).and_then(|(b, n)| cpu_load(b, n)),
                gpu: engine.map(|e| e.0).filter(|_| self.wanted.gpu),
                ram: memory(),
                down: most(self.down),
                up: most(self.up),
                gpu_heat,
                zone_heat: zones
                    .filter_map(|(_, t)| zone_heat(t))
                    .max_by(f32::total_cmp),
            }
        }

        /// The load of each processor at the last reading, in their order.
        pub fn cores(&self) -> Vec<f32> {
            in_order(values(self.cores))
        }

        /// The zone that the firmware names after the processor. Few do.
        pub fn cpu_heat(&self) -> Option<f32> {
            let zones = values(self.heat).into_iter();
            let own = zones.filter(|(name, _)| name.to_uppercase().contains("CPU"));
            own.filter_map(|(_, t)| zone_heat(t)).max_by(f32::total_cmp)
        }

        /// Turns per minute, when the driver of the graphics card says it.
        pub fn gpu_fan(&self) -> Option<u32> {
            self.fan
        }
    }

    impl Drop for Sampler {
        fn drop(&mut self) {
            unsafe { PdhCloseQuery(self.query) };
        }
    }

    /// Each instance of a counter with its value.
    fn values(counter: Option<PDH_HCOUNTER>) -> Vec<(String, f64)> {
        let Some(counter) = counter else {
            return Vec::new();
        };
        let (mut size, mut count) = (0, 0);
        let mut buf: Vec<u64> = Vec::new();
        // The list may grow between asking for its size and reading it.
        for _ in 0..3 {
            let out = (!buf.is_empty()).then(|| buf.as_mut_ptr().cast());
            let format = PDH_FMT_DOUBLE;
            let status = unsafe {
                PdhGetFormattedCounterArrayW(counter, format, &mut size, &mut count, out)
            };
            if status == PDH_MORE_DATA {
                buf.resize(size as usize / 8 + 1, 0);
                size = buf.len() as u32 * 8;
                continue;
            }
            if status != 0 || buf.is_empty() {
                break;
            }
            // SAFETY: Windows wrote `count` items there, whose names are in the same buffer.
            let items = unsafe {
                let first = buf.as_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
                std::slice::from_raw_parts(first, count as usize)
            };
            let valid = [PDH_CSTATUS_VALID_DATA, PDH_CSTATUS_NEW_DATA];
            return items
                .iter()
                .filter(|i| valid.contains(&i.FmtValue.CStatus))
                .map(|i| unsafe {
                    let name = String::from_utf16_lossy(i.szName.as_wide());
                    (name, i.FmtValue.Anonymous.doubleValue)
                })
                .collect();
        }
        Vec::new()
    }

    /// Idle and total time of all the processors.
    fn system_times() -> Option<(u64, u64)> {
        let [mut idle, mut kernel, mut user] = [FILETIME::default(); 3];
        let (i, k, u) = (
            Some(&raw mut idle),
            Some(&raw mut kernel),
            Some(&raw mut user),
        );
        unsafe { GetSystemTimes(i, k, u) }.ok()?;
        let ticks = |t: FILETIME| (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64;
        // The kernel time includes the idle time.
        Some((ticks(idle), ticks(kernel) + ticks(user)))
    }

    fn memory() -> Option<f32> {
        let mut m = MEMORYSTATUSEX {
            dwLength: size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        unsafe { GlobalMemoryStatusEx(&mut m) }.ok()?;
        Some(m.dwMemoryLoad as f32)
    }

    /// Its temperature and the speed of its fans, each when the driver says it.
    fn adapter_health((high, low): (u32, u32)) -> (Option<f32>, Option<u32>) {
        let mut open = D3DKMT_OPENADAPTERFROMLUID {
            AdapterLuid: LUID {
                LowPart: low,
                HighPart: high as i32,
            },
            ..Default::default()
        };
        unsafe {
            if D3DKMTOpenAdapterFromLuid(&mut open).is_err() {
                return (None, None);
            }
            let mut data = D3DKMT_ADAPTER_PERFDATA::default();
            let mut query = D3DKMT_QUERYADAPTERINFO {
                hAdapter: open.hAdapter,
                Type: KMTQAITYPE_ADAPTERPERFDATA,
                pPrivateDriverData: (&raw mut data).cast::<c_void>(),
                PrivateDriverDataSize: size_of::<D3DKMT_ADAPTER_PERFDATA>() as u32,
            };
            let status = D3DKMTQueryAdapterInfo(&mut query);
            let _ = D3DKMTCloseAdapter(&D3DKMT_CLOSEADAPTER {
                hAdapter: open.hAdapter,
            });
            // In tenths of a degree. 0 when the driver does not say.
            let known = |value: u32| (status.is_ok() && value > 0).then_some(value);
            let heat = known(data.Temperature).map(|t| t as f32 / 10.0);
            (heat, known(data.FanRPM))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Frames of these lengths, in milliseconds.
    fn frames(source: Source, lengths: impl IntoIterator<Item = i64>) -> (Frames, i64) {
        let mut frames = Frames::default();
        let mut time = SECOND;
        frames.add(source, time);
        for l in lengths {
            time += l * 10_000;
            frames.add(source, time);
        }
        (frames, time)
    }

    #[test]
    fn rates_of_a_game() {
        // 10 s at 100 per second, two frames of 50 ms, then one second at 200 per second.
        let lengths = [10; 1000].into_iter().chain([50; 2]).chain([5; 200]);
        let (frames, end) = frames(Source::Dxgi, lengths);
        let s = frames.stats(end).unwrap();
        assert!((s.fps - 200.0).abs() < 0.1, "{s:?}");
        assert!((s.average - 1202.0 / 11.1).abs() < 0.1, "{s:?}");
        // 12 slowest of 1202: two of 50 ms, ten of 10 ms.
        assert!((s.low - 60.0).abs() < 0.1, "{s:?}");
        assert_eq!(frames.graph(3), [5.0; 3]);
        assert_eq!(frames.graph(9999).len(), 1202);
    }

    #[test]
    fn few_or_old_frames() {
        assert_eq!(Frames::default().stats(0), None);
        let (one, end) = frames(Source::Dxgi, []);
        assert_eq!(one.stats(end), None);
        let (slow, end) = frames(Source::Dxgi, [2000]);
        assert_eq!(slow.stats(end).unwrap().fps, 0.5);
        assert!(slow.stats(end + STALE).is_some());
        assert_eq!(slow.stats(end + STALE + 1), None);
        // Only the window is kept, and a time that goes back is dropped.
        let (mut long, end) = frames(Source::Dxgi, [100; 1000]);
        assert_eq!(long.graph(9999).len(), 300);
        long.add(Source::Dxgi, end);
        long.add(Source::Dxgi, 0);
        assert_eq!(long.graph(9999).len(), 300);
    }

    #[test]
    fn one_source_counts() {
        let mut frames = Frames::default();
        for i in 1..=100 {
            frames.add(Source::Kernel, i * 100_000);
        }
        // A game in Vulkan that used DXGI once.
        frames.add(Source::Dxgi, 100_000);
        assert_eq!(frames.graph(999).len(), 99);
        for i in 1..=90 {
            frames.add(Source::Dxgi, i * 100_000);
        }
        assert_eq!(frames.graph(999).len(), 89);
    }

    #[test]
    fn load_of_the_pc() {
        assert_eq!(cpu_load((100, 1000), (150, 1200)), Some(75.0));
        assert_eq!(cpu_load((100, 1000), (100, 1000)), None);
        assert_eq!(cpu_load((100, 1000), (50, 2000)), None);
        assert!((zone_heat(3231.5).unwrap() - 50.0).abs() < 0.01);
        assert_eq!(zone_heat(0.0), None);
        assert_eq!(zone_heat(f64::NAN), None);
    }

    #[test]
    fn processors_come_in_order() {
        let all = [
            ("0,10", 3.0),
            ("0,_Total", 9.0),
            ("1,0", 120.0),
            ("0,2", 1.0),
            ("_Total", 9.0),
        ];
        let all = all.map(|(name, load)| (name.to_string(), load));
        assert_eq!(in_order(all.into()), [1.0, 3.0, 100.0]);
    }

    #[test]
    fn busiest_graphics_engine() {
        let engine = |pid, low, engine, load| {
            let name = format!("pid_{pid}_luid_0x00000001_0x{low}_phys_0_eng_{engine}_engtype_3D");
            (name, load)
        };
        let all = [
            engine(1, "0000C2A5", 0, 30.0),
            engine(2, "0000C2A5", 0, 25.0),
            engine(1, "0000C2A5", 1, 40.0),
            engine(1, "0000AAAA", 0, 50.0),
        ];
        assert_eq!(busiest_engine(&all), Some((55.0, (1, 0xC2A5))));
        assert_eq!(busiest_engine(&[("luid_x".into(), 3.0)]), None);
        assert_eq!(busiest_engine(&[("other".into(), 3.0)]), None);
        assert_eq!(busiest_engine(&[]), None);
    }
}
