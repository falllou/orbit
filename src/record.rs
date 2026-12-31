//! Films a screen to an MP4: H.264 by the graphics chip when it can, with the sound of the PC and
//! the microphone mixed in one AAC track. Used by `capture`.
// shortcut: the app needs Media Foundation to start at all, which the "N" editions of Windows only
// have once the Media Feature Pack is installed. Load it on demand if someone has one.

use std::collections::VecDeque;

/// Pictures per second.
const FPS: i64 = 30;
/// Sound samples per second, for each of the two channels.
const RATE: i64 = 48_000;
/// 100 ns, the unit of time of Media Foundation.
const SECOND: i64 = 10_000_000;

/// The sound of one device, laid on the clock of the film: a device sends nothing while it is
/// silent, and its clock drifts.
#[derive(Default)]
struct Track {
    samples: VecDeque<[i16; 2]>,
    /// Place in the film of the first of `samples`.
    start: i64,
}

impl Track {
    /// `at` is where the film was when the first sound of `data` was heard, if the device knows.
    fn push(&mut self, at: Option<i64>, data: &[[i16; 2]]) {
        // Less is only noise in the measure: cutting there would be heard.
        const SLACK: i64 = RATE / 50;
        let end = self.start + self.samples.len() as i64;
        let gap = at.map_or(0, |at| at.saturating_sub(end));
        let mut skipped = 0;
        if (SLACK..RATE * 10).contains(&gap) {
            self.samples.extend((0..gap).map(|_| [0; 2]));
        } else if gap < -SLACK {
            skipped = gap.unsigned_abs().min(data.len() as u64) as usize;
        }
        self.samples.extend(&data[skipped..]);
    }

    /// Adds the sound up to `end` into `mix`, which starts where the previous one ended.
    fn take(&mut self, end: i64, mix: &mut [[i32; 2]]) {
        for m in mix.iter_mut() {
            let [l, r] = self.samples.pop_front().unwrap_or_default();
            m[0] += l as i32;
            m[1] += r as i32;
        }
        self.start = end;
    }
}

/// Loud sounds together stop at the maximum instead of wrapping around.
fn to_pcm(mix: &[[i32; 2]]) -> Vec<u8> {
    let clamp = |s: &i32| (*s).clamp(i16::MIN as i32, i16::MAX as i32) as i16;
    mix.iter()
        .flatten()
        .flat_map(|s| clamp(s).to_le_bytes())
        .collect()
}

/// H.264 wants even sides.
fn even(w: i32, h: i32) -> (u32, u32) {
    (w.max(2) as u32 & !1, h.max(2) as u32 & !1)
}

/// Enough for text to stay sharp: 7.5 Mbit/s in 1080p, 30 in 4K.
fn bitrate(w: u32, h: u32) -> u32 {
    (w as u64 * h as u64 * FPS as u64 * 12 / 100).clamp(2_000_000, 40_000_000) as u32
}

#[cfg(windows)]
pub use win::*;

#[cfg(windows)]
mod win {
    use super::*;
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    use std::time::{Duration, Instant};
    use windows::Graphics::Capture::*;
    use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
    use windows::Graphics::DirectX::DirectXPixelFormat;
    use windows::Graphics::SizeInt32;
    use windows::Win32::Foundation::*;
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
    use windows::Win32::Graphics::Direct3D11::*;
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
    use windows::Win32::Graphics::Dxgi::IDXGIDevice;
    use windows::Win32::Graphics::Gdi::HMONITOR;
    use windows::Win32::Media::Audio::*;
    use windows::Win32::Media::MediaFoundation::*;
    use windows::Win32::System::Com::*;
    use windows::Win32::System::Performance::*;
    use windows::Win32::System::WinRT::Direct3D11::*;
    use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
    use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize};
    use windows::core::{Error, GUID, HSTRING, Interface, Result, factory};

    /// What to hear. Neither is on unless the user asked for it.
    #[derive(Clone, Copy, Default)]
    pub struct Sound {
        pub pc: bool,
        pub microphone: bool,
    }

    #[derive(Debug)]
    pub enum Problem {
        /// The screen could not be read, or the picture could not be encoded or written.
        Video(Error),
        PcSound(Error),
        /// No microphone, or Windows does not let this app use it.
        Microphone(Error),
    }

    impl From<Error> for Problem {
        fn from(e: Error) -> Problem {
            Problem::Video(e)
        }
    }

    /// Films until `stop`. `started` runs when the film begins. `Ok(Some(_))`: the file is good but
    /// ends early, because of that problem. On `Err` the file is of no use.
    /// Needs a thread of its own.
    pub fn record(
        monitor: HMONITOR,
        sound: Sound,
        path: &Path,
        stop: &AtomicBool,
        started: impl Fn(),
    ) -> std::result::Result<Option<Problem>, Problem> {
        unsafe {
            RoInitialize(RO_INIT_MULTITHREADED)?;
            let ready = MFStartup(MF_VERSION, MFSTARTUP_FULL);
            let result = match ready {
                Err(e) => Err(e.into()),
                Ok(()) => {
                    let begin = Instant::now();
                    let mut result = film(monitor, sound, path, true, stop, &started);
                    // Some chips refuse at the first pictures only. Later, the film is lost.
                    if let Err(Problem::Video(e)) = &result
                        && begin.elapsed() < Duration::from_secs(5)
                        && !stop.load(Relaxed)
                    {
                        crate::log(&format!("record: again without the graphics chip: {e}"));
                        result = film(monitor, sound, path, false, stop, &started);
                    }
                    let _ = MFShutdown();
                    result
                }
            };
            RoUninitialize();
            result
        }
    }

    /// The clock that Windows also stamps sounds with, in units of 100 ns.
    fn clock() -> i64 {
        let (mut now, mut per_second) = (0, 1);
        unsafe {
            let _ = QueryPerformanceCounter(&mut now);
            let _ = QueryPerformanceFrequency(&mut per_second);
        }
        (now as i128 * SECOND as i128 / per_second.max(1) as i128) as i64
    }

    fn film(
        monitor: HMONITOR,
        sound: Sound,
        path: &Path,
        hardware: bool,
        stop: &AtomicBool,
        started: &impl Fn(),
    ) -> std::result::Result<Option<Problem>, Problem> {
        let mut ears = Vec::new();
        if sound.pc {
            ears.push(Ear::open(eRender).map_err(Problem::PcSound)?);
        }
        if sound.microphone {
            ears.push(Ear::open(eCapture).map_err(Problem::Microphone)?);
        }
        let device = device()?;
        let mut eye = Eye::open(monitor, &device)?;
        let wait = Instant::now();
        while !eye.look()? {
            if wait.elapsed() > Duration::from_secs(3) {
                return Err(Error::new(E_FAIL, "no picture from the screen").into());
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let writer = Writer::open(path, &device, eye.size, !ears.is_empty(), hardware)?;

        let start = clock();
        started();
        let (mut picture, mut heard) = (0, 0);
        let mut problem = None;
        while !stop.load(Relaxed) {
            let mut tick = || -> Result<bool> {
                eye.look()?;
                writer.picture(&eye.last, picture)?;
                // Late by a fifth of a second, for the sounds still on their way.
                let end = (clock() - start) * RATE / SECOND - RATE / 5;
                writer.sound(&mut ears, start, &mut heard, end)?;
                Ok(eye.resized)
            };
            match tick() {
                Ok(false) => {}
                Ok(true) => {
                    crate::log("record: ended, the screen changed");
                    break;
                }
                Err(e) => {
                    problem = Some(Problem::Video(e));
                    break;
                }
            }
            // The next one that is not late: a slow moment skips pictures, it does not pile them.
            let next = ((clock() - start) * FPS / SECOND + 1).max(picture + 1);
            picture = next;
            let left = start + next * SECOND / FPS - clock();
            std::thread::sleep(Duration::from_nanos(left.max(0) as u64 * 100));
        }
        if problem.is_none() {
            let end = (clock() - start) * RATE / SECOND;
            let written = writer.sound(&mut ears, start, &mut heard, end);
            problem = written.err().map(Problem::Video);
        }
        // An encoder that refused from the start leaves nothing to keep.
        if picture < 2 * FPS
            && let Some(first) = problem
        {
            return Err(first);
        }
        // Writes the index of the MP4, without which nothing can play it.
        match (unsafe { writer.sink.Finalize() }, problem) {
            (Ok(()), problem) => Ok(problem),
            (Err(_), Some(first)) => Err(first),
            (Err(e), None) => Err(e.into()),
        }
    }

    // shortcut: on the main graphics chip, copies from a screen wired to another one are slower
    fn device() -> Result<ID3D11Device> {
        let mut device = None;
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                None,
            )?;
            let device: ID3D11Device = device.ok_or(E_POINTER)?;
            // The encoder uses it from its own threads.
            let _ = device
                .cast::<ID3D11Multithread>()?
                .SetMultithreadProtected(true);
            Ok(device)
        }
    }

    // shortcut: 8 bits per colour, so an HDR screen looks flat; ask for 16 if it is wanted
    struct Eye {
        ctx: ID3D11DeviceContext,
        pool: Direct3D11CaptureFramePool,
        session: GraphicsCaptureSession,
        full: SizeInt32,
        size: (u32, u32),
        /// A copy of the newest picture: Windows gives one only when the screen changes.
        last: ID3D11Texture2D,
        resized: bool,
    }

    impl Eye {
        fn open(monitor: HMONITOR, device: &ID3D11Device) -> Result<Eye> {
            unsafe {
                let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
                let item: GraphicsCaptureItem = interop.CreateForMonitor(monitor)?;
                let full = item.Size()?;
                let size = even(full.Width, full.Height);
                let shared: IDirect3DDevice =
                    CreateDirect3D11DeviceFromDXGIDevice(&device.cast::<IDXGIDevice>()?)?.cast()?;
                let format = DirectXPixelFormat::B8G8R8A8UIntNormalized;
                let pool =
                    Direct3D11CaptureFramePool::CreateFreeThreaded(&shared, format, 2, full)?;
                let session = pool.CreateCaptureSession(&item)?;
                let desc = D3D11_TEXTURE2D_DESC {
                    Width: size.0,
                    Height: size.1,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                    ..Default::default()
                };
                let mut last = None;
                device.CreateTexture2D(&desc, None, Some(&mut last))?;
                let eye = Eye {
                    ctx: device.GetImmediateContext()?,
                    pool,
                    session,
                    full,
                    size,
                    last: last.ok_or(E_POINTER)?,
                    resized: false,
                };
                eye.session.StartCapture()?;
                Ok(eye)
            }
        }

        /// Takes the newest picture. False when nothing changed.
        fn look(&mut self) -> Result<bool> {
            let mut newest = None;
            loop {
                match self.pool.TryGetNextFrame() {
                    Ok(frame) => {
                        if let Some(old) = newest.replace(frame) {
                            old.Close()?;
                        }
                    }
                    // Windows reports "none" as a success without a picture.
                    Err(e) if e.code().is_ok() => break,
                    Err(e) => return Err(e),
                }
            }
            let Some(frame) = newest else {
                return Ok(false);
            };
            self.resized |= frame.ContentSize()? != self.full;
            if !self.resized {
                let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
                let area = D3D11_BOX {
                    right: self.size.0,
                    bottom: self.size.1,
                    back: 1,
                    ..Default::default()
                };
                unsafe {
                    let texture: ID3D11Texture2D = access.GetInterface()?;
                    let (to, area) = (&self.last, Some(&raw const area));
                    self.ctx
                        .CopySubresourceRegion(to, 0, 0, 0, 0, &texture, 0, area);
                }
            }
            frame.Close()?;
            Ok(true)
        }
    }

    impl Drop for Eye {
        fn drop(&mut self) {
            // Takes the yellow border off the screen now, not when the last reference goes.
            let _ = self.session.Close();
            let _ = self.pool.Close();
        }
    }

    struct Writer {
        sink: IMFSinkWriter,
        ctx: ID3D11DeviceContext,
        /// Textures that the encoder gives back once it has read them.
        samples: IMFVideoSampleAllocatorEx,
        video: u32,
        audio: Option<u32>,
    }

    fn attributes() -> Result<IMFAttributes> {
        let mut a = None;
        unsafe { MFCreateAttributes(&mut a, 4)? };
        Ok(a.ok_or(E_POINTER)?)
    }

    fn pair(high: u32, low: u32) -> u64 {
        (high as u64) << 32 | low as u64
    }

    fn video_type(format: &GUID, (w, h): (u32, u32)) -> Result<IMFMediaType> {
        unsafe {
            let t = MFCreateMediaType()?;
            t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            t.SetGUID(&MF_MT_SUBTYPE, format)?;
            t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
            t.SetUINT64(&MF_MT_FRAME_SIZE, pair(w, h))?;
            t.SetUINT64(&MF_MT_FRAME_RATE, pair(FPS as u32, 1))?;
            t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
            Ok(t)
        }
    }

    fn audio_type(format: &GUID, bytes_per_second: u32) -> Result<IMFMediaType> {
        unsafe {
            let t = MFCreateMediaType()?;
            t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
            t.SetGUID(&MF_MT_SUBTYPE, format)?;
            t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
            t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE as u32)?;
            t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
            t.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, bytes_per_second)?;
            Ok(t)
        }
    }

    impl Writer {
        // shortcut: the encoder decides the largest picture, about 4096 wide on many chips. Scale
        // the picture down first if someone films a wider screen.
        fn open(
            path: &Path,
            device: &ID3D11Device,
            size: (u32, u32),
            sound: bool,
            hardware: bool,
        ) -> Result<Writer> {
            unsafe {
                let (mut token, mut manager) = (0, None);
                MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
                let manager: IMFDXGIDeviceManager = manager.ok_or(E_POINTER)?;
                manager.ResetDevice(device, token)?;

                let options = attributes()?;
                if hardware {
                    options.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
                }
                options.SetUnknown(&MF_SINK_WRITER_D3D_MANAGER, &manager)?;
                let sink = MFCreateSinkWriterFromURL(&HSTRING::from(path), None, &options)?;

                let out = video_type(&MFVideoFormat_H264, size)?;
                out.SetUINT32(&MF_MT_AVG_BITRATE, bitrate(size.0, size.1))?;
                out.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
                let video = sink.AddStream(&out)?;
                let input = video_type(&MFVideoFormat_ARGB32, size)?;
                // Without it, Windows may take RGB for upside down.
                input.SetUINT32(&MF_MT_DEFAULT_STRIDE, size.0 * 4)?;
                sink.SetInputMediaType(video, &input, None)?;

                let mut audio = None;
                if sound {
                    // 160 kbit/s: the encoder only takes 12000, 16000, 20000 or 24000 bytes.
                    let i = sink.AddStream(&audio_type(&MFAudioFormat_AAC, 20_000)?)?;
                    let pcm = audio_type(&MFAudioFormat_PCM, RATE as u32 * 4)?;
                    pcm.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4)?;
                    sink.SetInputMediaType(i, &pcm, None)?;
                    audio = Some(i);
                }
                sink.BeginWriting()?;
                let chip = on_chip(&sink, video);
                crate::log(&format!("record: encoder on the graphics chip: {chip}"));

                let mut raw = std::ptr::null_mut();
                MFCreateVideoSampleAllocatorEx(&IMFVideoSampleAllocatorEx::IID, &mut raw)?;
                if raw.is_null() {
                    return Err(E_POINTER.into());
                }
                let samples = IMFVideoSampleAllocatorEx::from_raw(raw);
                samples.SetDirectXManager(&manager)?;
                let kind = attributes()?;
                let bind = D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE;
                kind.SetUINT32(&MF_SA_D3D11_BINDFLAGS, bind.0 as u32)?;
                samples.InitializeSampleAllocatorEx(2, 12, &kind, &input)?;
                Ok(Writer {
                    sink,
                    ctx: device.GetImmediateContext()?,
                    samples,
                    video,
                    audio,
                })
            }
        }

        /// `n`: number of the picture since the start of the film.
        fn picture(&self, texture: &ID3D11Texture2D, n: i64) -> Result<()> {
            unsafe {
                let sample = match self.samples.AllocateSample() {
                    // The encoder is behind: the previous picture stays a little longer.
                    Err(e) if e.code() == MF_E_SAMPLEALLOCATOR_EMPTY => return Ok(()),
                    other => other?,
                };
                let buffer = sample.GetBufferByIndex(0)?;
                let gpu: IMFDXGIBuffer = buffer.cast()?;
                let mut raw = std::ptr::null_mut();
                gpu.GetResource(&ID3D11Texture2D::IID, &mut raw)?;
                if raw.is_null() {
                    return Err(E_POINTER.into());
                }
                let to = ID3D11Texture2D::from_raw(raw);
                let layer = gpu.GetSubresourceIndex()?;
                self.ctx
                    .CopySubresourceRegion(&to, layer, 0, 0, 0, texture, 0, None);
                // Empty by default, whatever the texture holds.
                buffer.SetCurrentLength(buffer.cast::<IMF2DBuffer>()?.GetContiguousLength()?)?;
                if n == 0 {
                    sample.SetUINT32(&MFSampleExtension_Discontinuity, 1)?;
                }
                sample.SetSampleTime(n * SECOND / FPS)?;
                sample.SetSampleDuration(SECOND / FPS)?;
                self.sink.WriteSample(self.video, &sample)
            }
        }

        /// Writes what was heard from `*from` to `to`, counted in samples since `start`.
        fn sound(&self, ears: &mut [Ear], start: i64, from: &mut i64, to: i64) -> Result<()> {
            let Some(stream) = self.audio else {
                return Ok(());
            };
            for ear in ears.iter_mut() {
                ear.listen(start);
            }
            // In pieces: after the PC slept, hours are missing.
            while *from < to {
                let end = to.min(*from + RATE);
                let mut mix = vec![[0; 2]; (end - *from) as usize];
                for ear in ears.iter_mut() {
                    ear.track.take(end, &mut mix);
                }
                let pcm = to_pcm(&mix);
                unsafe {
                    let buffer = MFCreateMemoryBuffer(pcm.len() as u32)?;
                    let mut data = std::ptr::null_mut();
                    buffer.Lock(&mut data, None, None)?;
                    std::ptr::copy_nonoverlapping(pcm.as_ptr(), data, pcm.len());
                    buffer.Unlock()?;
                    buffer.SetCurrentLength(pcm.len() as u32)?;
                    let sample = MFCreateSample()?;
                    sample.AddBuffer(&buffer)?;
                    sample.SetSampleTime(*from * SECOND / RATE)?;
                    sample.SetSampleDuration((end - *from) * SECOND / RATE)?;
                    self.sink.WriteSample(stream, &sample)?;
                }
                *from = end;
            }
            Ok(())
        }
    }

    /// Whether one of the transforms of the stream belongs to the graphics chip.
    fn on_chip(sink: &IMFSinkWriter, stream: u32) -> bool {
        let Ok(sink) = sink.cast::<IMFSinkWriterEx>() else {
            return false;
        };
        (0..8).any(|i| {
            let mut transform = None;
            let found = unsafe { sink.GetTransformForStream(stream, i, None, &mut transform) };
            let url = &MFT_ENUM_HARDWARE_URL_Attribute;
            found.is_ok()
                && transform
                    .and_then(|t: IMFTransform| unsafe { t.GetAttributes() }.ok())
                    .is_some_and(|a| unsafe { a.GetStringLength(url) }.is_ok())
        })
    }

    /// One audio device: what the PC plays, or the microphone.
    struct Ear {
        flow: EDataFlow,
        /// `None` while the device is gone.
        client: Option<(IAudioClient, IAudioCaptureClient)>,
        retry: Instant,
        track: Track,
    }

    impl Ear {
        fn open(flow: EDataFlow) -> Result<Ear> {
            Ok(Ear {
                flow,
                client: Some(connect(flow)?),
                retry: Instant::now(),
                track: Track::default(),
            })
        }

        /// Reads what came since the last time. When the device goes away, takes the new default
        /// one as soon as there is one, and the film is silent meanwhile.
        // shortcut: another default device chosen while this one still works is not followed
        fn listen(&mut self, start: i64) {
            if self.client.is_none() && Instant::now() >= self.retry {
                self.client = connect(self.flow).ok();
                self.retry = Instant::now() + Duration::from_secs(1);
            }
            if let Some((_, capture)) = &self.client
                && let Err(e) = drain(capture, &mut self.track, start)
            {
                crate::log(&format!("record: sound device lost: {e}"));
                self.client = None;
            }
        }
    }

    fn connect(flow: EDataFlow) -> Result<(IAudioClient, IAudioCaptureClient)> {
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as u16,
            nChannels: 2,
            nSamplesPerSec: RATE as u32,
            nAvgBytesPerSec: RATE as u32 * 4,
            nBlockAlign: 4,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        // Windows converts from the format of the device.
        let mut flags =
            AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        if flow == eRender {
            flags |= AUDCLNT_STREAMFLAGS_LOOPBACK;
        }
        unsafe {
            let devices: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let device = devices.GetDefaultAudioEndpoint(flow, eConsole)?;
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
            // Two seconds of room, for the moments when the encoder makes us wait.
            client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                flags,
                2 * SECOND,
                0,
                &format,
                None,
            )?;
            let capture = client.GetService()?;
            client.Start()?;
            Ok((client, capture))
        }
    }

    fn drain(capture: &IAudioCaptureClient, track: &mut Track, start: i64) -> Result<()> {
        unsafe {
            while capture.GetNextPacketSize()? > 0 {
                let (mut data, mut count, mut flags, mut at) = (std::ptr::null_mut(), 0, 0, 0);
                capture.GetBuffer(&mut data, &mut count, &mut flags, None, Some(&mut at))?;
                let has = |f: _AUDCLNT_BUFFERFLAGS| flags & f.0 as u32 != 0;
                let at = (!has(AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR))
                    .then(|| (at as i64 - start) as i128 * RATE as i128 / SECOND as i128)
                    .map(|at| at as i64);
                if has(AUDCLNT_BUFFERFLAGS_SILENT) || data.is_null() {
                    track.push(at, &vec![[0; 2]; count as usize]);
                } else {
                    // SAFETY: `count` pairs of 16 bits, in the format given to `Initialize`.
                    let pairs = std::slice::from_raw_parts(data as *const [i16; 2], count as usize);
                    track.push(at, pairs);
                }
                capture.ReleaseBuffer(count)?;
            }
        }
        Ok(())
    }

    /// `--probe-record`, with `--mic` for the microphone: films five seconds to a temporary file,
    /// reads it back, logs what is in it, and deletes it.
    pub fn probe(monitor: HMONITOR) {
        let path = std::env::temp_dir().join("orbit-probe.mp4");
        let sound = Sound {
            pc: true,
            microphone: std::env::args().any(|a| a == "--mic"),
        };
        let stop = AtomicBool::new(false);
        let result = std::thread::scope(|s| {
            s.spawn(|| {
                std::thread::sleep(Duration::from_secs(5));
                stop.store(true, Relaxed);
            });
            record(monitor, sound, &path, &stop, || {})
        });
        let read = match result {
            Ok(None) => check(&path).unwrap_or_else(|e| format!("cannot be read back: {e}")),
            other => format!("failed: {other:?}"),
        };
        let _ = std::fs::remove_file(&path);
        crate::log(&format!("record probe: {read}"));
    }

    fn check(path: &Path) -> Result<String> {
        let size = path.metadata().map_or(0, |m| m.len());
        unsafe {
            RoInitialize(RO_INIT_MULTITHREADED)?;
            MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
            let reader = MFCreateSourceReaderFromURL(&HSTRING::from(path), None)?;
            let any = MF_SOURCE_READER_ANY_STREAM.0 as u32;
            reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, true)?;
            let (mut counts, mut last, mut ended) = ([0; 2], [0; 2], 0);
            loop {
                let (mut stream, mut flags, mut time, mut sample) = (0, 0, 0, None);
                let to = (
                    Some(&raw mut stream),
                    Some(&raw mut flags),
                    Some(&raw mut time),
                );
                reader.ReadSample(any, 0, to.0, to.1, to.2, Some(&mut sample))?;
                if sample.is_some() && stream < 2 {
                    counts[stream as usize] += 1;
                    last[stream as usize] = time / (SECOND / 1000);
                }
                ended += (flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0) as u32;
                // Two streams, thus two ends.
                if ended == 2 || flags & MF_SOURCE_READERF_ERROR.0 as u32 != 0 {
                    break;
                }
            }
            Ok(format!(
                "{size} bytes; packets, video then sound: {counts:?}; last one at {last:?} ms"
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heard(t: &mut Track, from: i64, to: i64) -> Vec<i32> {
        let mut mix = vec![[0; 2]; (to - from) as usize];
        t.take(to, &mut mix);
        mix.iter().map(|m| m[0]).collect()
    }

    #[test]
    fn silence_fills_the_gaps_and_keeps_the_time() {
        let mut t = Track::default();
        t.push(Some(0), &[[1; 2]; 10]);
        // A small error in the clock is not a gap.
        t.push(Some(15), &[[2; 2]; 10]);
        t.push(Some(5000), &[[3; 2]; 10]);
        let all = heard(&mut t, 0, 6000);
        assert!(all[..10].iter().all(|s| *s == 1) && all[10..20].iter().all(|s| *s == 2));
        assert!(all[20..5000].iter().all(|s| *s == 0) && all[5000..5010].iter().all(|s| *s == 3));
        assert!(all[5010..].iter().all(|s| *s == 0));
        // The device said nothing for long: the next sound still falls at its place.
        heard(&mut t, 6000, 500_000);
        t.push(Some(501_000), &[[4; 2]; 1]);
        assert_eq!(heard(&mut t, 500_000, 501_001)[1000], 4);
    }

    #[test]
    fn late_or_absurd_times() {
        let mut t = Track::default();
        // Heard before the film began.
        t.push(Some(-5000), &[[9; 2]; 4000]);
        assert!(t.samples.is_empty());
        t.push(Some(-2000), &[[9; 2]; 4000]);
        assert_eq!(t.samples.len(), 2000);
        t.push(Some(i64::MAX), &[[1; 2]; 3]);
        t.push(Some(i64::MIN), &[[1; 2]; 3]);
        t.push(None, &[[1; 2]; 3]);
        assert_eq!(t.samples.len(), 2006);
    }

    #[test]
    fn sounds_mix_without_wrapping() {
        let mut mix = [[0; 2]; 2];
        for loud in [[i16::MAX, i16::MIN], [i16::MAX, i16::MIN]] {
            let mut t = Track::default();
            t.push(None, &[loud]);
            t.take(2, &mut mix);
        }
        assert_eq!(to_pcm(&mix), [0xff, 0x7f, 0x00, 0x80, 0, 0, 0, 0]);
    }

    #[test]
    fn picture_sizes() {
        assert_eq!(even(1367, 769), (1366, 768));
        assert_eq!(even(0, -1), (2, 2));
        assert_eq!(bitrate(1920, 1080), 7_464_960);
        assert_eq!(bitrate(7680, 4320), 40_000_000);
    }
}
