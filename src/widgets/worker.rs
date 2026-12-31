//! What takes time is done here, on a second thread: the one of the windows is tied to the desktop
//! and must never wait.

use super::care;
use super::feeds::{self, Account, Quote, Reading};
use super::gif::Gif;
use super::online::{self, Air, Place, Weather, Wind};
use super::{Picture, Row};
use crate::json::{Json, parse_json};
use crate::net;
use crate::panel::Waker;
use crate::plans::{self, Figures, Plan};
use std::cell::{Cell, OnceCell};
use std::net::{SocketAddr, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Devices::Bluetooth::BluetoothCacheMode;
use windows::Devices::Bluetooth::GenericAttributeProfile::*;
use windows::Devices::Enumeration::DeviceInformation;
use windows::Networking::Connectivity::NetworkInformation;
use windows::Storage::Streams::DataReader;
use windows::Win32::Foundation::{E_INVALIDARG, GENERIC_READ};
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::NetworkManagement::IpHelper::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::{
    SHCreateMemStream, SHERB_NOCONFIRMATION, SHEmptyRecycleBinW, SHQUERYRBINFO, SHQueryRecycleBinW,
};
use windows::core::{Error, HSTRING, Result, w};

pub enum Ask {
    Disks {
        fr: bool,
    },
    Bluetooth,
    /// The `nth` picture of a folder, from the start again after the last one.
    Photo {
        folder: PathBuf,
        nth: usize,
    },
    Cover(Arc<Vec<u8>>),
    Place {
        city: String,
        fr: bool,
    },
    Weather(Place),
    Air(Place),
    Rate {
        from: String,
        to: String,
    },
    Ping(String),
    Site(String),
    /// With the time now, and what to add for the one of this PC.
    /// Whether to ask Claude Code too, then the time.
    Plan(Plan, bool, f64, f64),
    GitHub(String),
    Followers(Account),
    Stocks(Vec<String>),
    /// The next picture of a GIF.
    Frame(Arc<Mutex<Gif>>),
    /// The network that leads to the Internet.
    Network,
    Bin,
    /// The user confirmed.
    EmptyBin,
    Wind(Place),
    /// Each coin, as it is shown and as the server names it, then the currency.
    Coins(Vec<(String, String)>, &'static str),
    /// The first pictures of a folder, one for each face of a cube.
    Faces(PathBuf),
    /// How hot each disk is.
    Heat,
    /// The user clicked for these.
    FreeMemory,
    TempSize,
    /// The user confirmed these.
    CleanTemp,
    Speed,
}

#[derive(Clone)]
pub enum Answer {
    Rows(Vec<Row>),
    Picture(Arc<Picture>),
    Place(Place),
    Weather(Weather),
    Air(Air),
    /// The value of one unit, and the date it was set.
    Rate(f64, String),
    /// Milliseconds, when there was a reply.
    Ping(Option<u32>),
    /// The status and the milliseconds, when there was a reply.
    Site(Option<(u32, u32)>),
    /// With what tells that it changed.
    Plan(Figures, Option<Arc<plans::Watch>>),
    /// When each contribution was made, and whether there may be more.
    GitHub(Vec<f64>, bool),
    Followers(u64),
    /// Each symbol, without a price when it is not known. Empty when the user gave no key.
    Stocks(Vec<(String, Option<Quote>)>),
    /// A picture, and how long it stays.
    Frame(Arc<Picture>, Duration),
    /// The server does not know what was typed.
    Unknown,
    /// Its name, and the bars of the Wi-Fi. Without a name, there is no connection.
    Network(String, Option<u8>),
    /// Bytes in the recycle bin, and how many things.
    Bin(u64, u64),
    Wind(Wind),
    Pictures(Vec<Arc<Picture>>),
    /// The number of each disk that says it, in °C.
    Heat(Vec<(u32, i16)>),
    /// Bytes of memory given back.
    Freed(u64),
    /// Bytes that may be erased, then bytes erased.
    TempSize(u64),
    Cleaned(u64),
    /// Millions of bits per second, when it could be measured.
    Speed(Option<f64>),
}

/// `Err` holds the least time to wait before asking again.
pub type Reply = std::result::Result<Answer, Duration>;

/// After a failure, unless the server asks for more.
const RETRY: Duration = Duration::from_secs(300);
/// After too many requests or a refusal, when the server does not say how long to wait.
const REFUSED: Duration = Duration::from_secs(3600);

type Lines = (Sender<(u64, Ask)>, Receiver<(u64, Reply)>);

/// Starts its thread at the first question, and others at the first picture of a GIF, which would
/// wait for a slow server otherwise, and for the long works the user asks for by a click.
pub struct Worker {
    waker: Waker,
    started: OnceCell<Lines>,
    pictures: OnceCell<Lines>,
    works: OnceCell<Lines>,
    stop: Arc<AtomicBool>,
    last: Cell<u64>,
}

impl Worker {
    pub fn new(waker: Waker) -> Worker {
        Worker {
            waker,
            started: OnceCell::new(),
            pictures: OnceCell::new(),
            works: OnceCell::new(),
            stop: Arc::default(),
            last: Cell::new(0),
        }
    }

    /// The number that the reply will have.
    pub fn ask(&self, ask: Ask) -> u64 {
        let number = self.last.get() + 1;
        self.last.set(number);
        // The shell wants to be asked from an apartment, which the thread of the works is.
        let com = match ask {
            Ask::EmptyBin | Ask::FreeMemory | Ask::TempSize | Ask::CleanTemp | Ask::Speed => {
                COINIT_APARTMENTTHREADED
            }
            _ => COINIT_MULTITHREADED,
        };
        let lines = match ask {
            Ask::Frame(_) => &self.pictures,
            Ask::EmptyBin | Ask::FreeMemory | Ask::TempSize | Ask::CleanTemp | Ask::Speed => {
                &self.works
            }
            _ => &self.started,
        };
        let (tx, _) = lines.get_or_init(|| {
            let (tx, questions) = channel();
            let (replies, rx) = channel();
            let (waker, stop) = (self.waker, self.stop.clone());
            std::thread::spawn(move || run(com, &questions, &replies, waker, &stop));
            (tx, rx)
        });
        let _ = tx.send((number, ask));
        number
    }

    pub fn replies(&self) -> Vec<(u64, Reply)> {
        let lines = [&self.started, &self.pictures, &self.works].into_iter();
        let lines = lines.filter_map(|l| l.get());
        lines.flat_map(|(_, rx)| rx.try_iter()).collect()
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        // A request in flight gives up, then the thread ends with the channel.
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn run(
    com: COINIT,
    questions: &Receiver<(u64, Ask)>,
    replies: &Sender<(u64, Reply)>,
    waker: Waker,
    stop: &AtomicBool,
) {
    let _ = unsafe { CoInitializeEx(None, com) };
    while let Ok((number, ask)) = questions.recv() {
        if stop.load(Ordering::Relaxed) || replies.send((number, answer(ask, stop, waker))).is_err()
        {
            return;
        }
        waker.wake();
    }
}

fn answer(ask: Ask, stop: &AtomicBool, waker: Waker) -> Reply {
    let wanted = || !stop.load(Ordering::Relaxed);
    let or_retry = |what: &str, result: Result<Answer>| {
        result.map_err(|e| {
            crate::log(&format!("widgets, {what}: {e}"));
            RETRY
        })
    };
    match ask {
        Ask::Disks { fr } => Ok(Answer::Rows(disks(fr))),
        Ask::Bluetooth => or_retry("bluetooth", bluetooth().map(Answer::Rows)),
        Ask::Photo { folder, nth } => or_retry("photo", photo(&folder, nth)),
        Ask::Cover(bytes) => or_retry("cover", cover(&bytes)),
        Ask::Place { city, fr } => json("place", &online::place_url(&city, fr), &wanted, |json| {
            Some(online::read_place(json).map_or(Answer::Unknown, Answer::Place))
        }),
        Ask::Weather(place) => json("weather", &online::weather_url(&place), &wanted, |json| {
            online::read_weather(json).map(Answer::Weather)
        }),
        Ask::Air(place) => json("air", &online::air_url(&place), &wanted, |json| {
            online::read_air(json).map(Answer::Air)
        }),
        Ask::Rate { from, to } => json("rate", &online::rate_url(&from, &to), &wanted, |json| {
            let rate = online::read_rate(json, &to);
            Some(rate.map_or(Answer::Unknown, |(rate, date)| Answer::Rate(rate, date)))
        }),
        Ask::Ping(host) => or_retry("ping", ping(&host).map(Answer::Ping)),
        Ask::Site(url) => Ok(Answer::Site(site(&url, &wanted))),
        Ask::Plan(plan, asks, now, offset) => {
            let (figures, watch) = plans::read((plan, asks), now, offset, waker, &wanted);
            Ok(Answer::Plan(figures, watch.map(Arc::new)))
        }
        Ask::GitHub(user) => github(&user, &wanted),
        Ask::Followers(account) => json("followers", &account.url(), &wanted, |json| {
            Some(
                account
                    .read(json)
                    .map_or(Answer::Unknown, Answer::Followers),
            )
        }),
        Ask::Stocks(symbols) => stocks(symbols, &wanted),
        Ask::Frame(gif) => {
            // Only this thread changes it: a lock left by a panic does not exist.
            let next = gif.lock().unwrap_or_else(|e| e.into_inner()).next();
            or_retry("gif", next.map(|(p, stay)| Answer::Frame(p, stay)))
        }
        Ask::Network => Ok(network().unwrap_or(Answer::Network(String::new(), None))),
        Ask::Bin => or_retry("bin", bin()),
        Ask::EmptyBin => {
            // Refused or stopped by the user: what is left is shown.
            if let Err(e) = unsafe { SHEmptyRecycleBinW(None, None, SHERB_NOCONFIRMATION) } {
                crate::log(&format!("widgets, bin not emptied: {e}"));
            }
            or_retry("bin", bin())
        }
        Ask::Wind(place) => json("wind", &online::wind_url(&place), &wanted, |json| {
            online::read_wind(json).map(Answer::Wind)
        }),
        Ask::Coins(coins, money) => json(
            "crypto",
            &feeds::coins_url(&coins, money),
            &wanted,
            |json| Some(Answer::Stocks(feeds::read_coins(json, &coins, money))),
        ),
        Ask::Faces(folder) => or_retry("faces", faces(&folder)),
        Ask::Heat => Ok(Answer::Heat(care::disks_heat())),
        Ask::FreeMemory => Ok(Answer::Freed(care::free_memory())),
        Ask::TempSize => Ok(Answer::TempSize(care::temp_size(&wanted))),
        Ask::CleanTemp => Ok(Answer::Cleaned(care::clean_temp(&wanted))),
        Ask::Speed => Ok(Answer::Speed(speed(&wanted))),
    }
}

/// What the test of the speed downloads at most, in millions of bytes, for how many seconds, and
/// from where. The dialog says all three.
pub const TEST: (u64, u64, &str) = (25, 10, "speed.cloudflare.com");

fn speed(wanted: &dyn Fn() -> bool) -> Option<f64> {
    let (millions, seconds, host) = TEST;
    let most = millions * 1_000_000;
    let url = format!("https://{host}/__down?bytes={most}");
    match net::measure(&url, most, Duration::from_secs(seconds), wanted) {
        // Too little would say nothing true.
        Ok((200, bytes, took)) if bytes > 100_000 && !took.is_zero() => {
            Some(bytes as f64 * 8.0 / 1e6 / took.as_secs_f64())
        }
        Ok((status, ..)) => {
            crate::log(&format!("widgets, speed: status {status}"));
            None
        }
        Err(e) => {
            crate::log(&format!("widgets, speed: {e}"));
            None
        }
    }
}

fn network() -> Result<Answer> {
    let profile = NetworkInformation::GetInternetConnectionProfile()?;
    let bars = profile.GetSignalBars().and_then(|b| b.Value()).ok();
    Ok(Answer::Network(
        profile.ProfileName()?.to_string_lossy(),
        bars,
    ))
}

/// Of all the disks.
fn bin() -> Result<Answer> {
    let mut info = SHQUERYRBINFO {
        cbSize: size_of::<SHQUERYRBINFO>() as u32,
        ..Default::default()
    };
    unsafe { SHQueryRecycleBinW(None, &mut info)? };
    // Packed on 32 bits: copied before use.
    let (bytes, count) = (info.i64Size, info.i64NumItems);
    Ok(Answer::Bin(bytes.max(0) as u64, count.max(0) as u64))
}

/// What a server says. The log tells which one failed, never what was asked.
fn json(
    what: &str,
    url: &str,
    wanted: &dyn Fn() -> bool,
    read: impl Fn(&Json) -> Option<Answer>,
) -> Reply {
    let reply = load(what, url, wanted)?;
    if reply == Json::Null {
        return Ok(Answer::Unknown);
    }
    match read(&reply) {
        Some(answer) => Ok(answer),
        None => {
            crate::log(&format!("widgets, {what}: reply not understood"));
            Err(RETRY)
        }
    }
}

/// `Json::Null` for what the server does not know.
fn load(what: &str, url: &str, wanted: &dyn Fn() -> bool) -> std::result::Result<Json, Duration> {
    let failed = |why: String, wait: Duration| {
        crate::log(&format!("widgets, {what}: {why}"));
        Err(wait)
    };
    match net::get(url, wanted) {
        Ok(r) if r.status == 200 => match parse_json(&r.body) {
            Some(reply) => Ok(reply),
            None => failed("reply not understood".into(), RETRY),
        },
        // What was typed is refused: asking again would not help.
        Ok(r) if matches!(r.status, 400 | 404 | 422) => Ok(Json::Null),
        Ok(r) => {
            let refused = matches!(r.status, 401 | 403 | 429);
            let asked = r
                .retry_after
                .map(|s| Duration::from_secs(s.min(86_400).into()));
            let least = if refused { REFUSED } else { RETRY };
            failed(
                format!("status {}", r.status),
                asked.map_or(least, |a| a.max(RETRY)),
            )
        }
        Err(e) => failed(e.to_string(), RETRY),
    }
}

fn github(user: &str, wanted: &dyn Fn() -> bool) -> Reply {
    let (mut all, mut more) = (Vec::new(), true);
    for page in 1..=feeds::PAGES {
        let reply = load("github", &feeds::events_url(user, page), wanted)?;
        // After the last page, GitHub refuses the next one.
        let Some((times, full)) = feeds::read_events(&reply) else {
            if page == 1 {
                return Ok(Answer::Unknown);
            }
            more = false;
            break;
        };
        all.extend(times);
        more = full;
        if !full {
            break;
        }
    }
    Ok(Answer::GitHub(all, more))
}

const STOCK_KEY: &str = "widgets-stocks.key";

/// Encrypted by Windows for this user.
pub fn save_stock_key(key: &str) -> Result<()> {
    let path = crate::store::path(STOCK_KEY).ok_or_else(|| Error::from(E_INVALIDARG))?;
    let secret = crate::clipboard::crypt(key.as_bytes(), true)?;
    Ok(crate::store::replace_file(&path, &secret)?)
}

fn stock_key() -> Option<String> {
    let secret = std::fs::read(crate::store::path(STOCK_KEY)?).ok()?;
    String::from_utf8(crate::clipboard::crypt(&secret, false).ok()?).ok()
}

fn stocks(symbols: Vec<String>, wanted: &dyn Fn() -> bool) -> Reply {
    let Some(key) = stock_key() else {
        return Ok(Answer::Stocks(Vec::new()));
    };
    let mut quotes = Vec::new();
    for symbol in symbols {
        if !quotes.is_empty() {
            // A free key has a limit per second too.
            std::thread::sleep(Duration::from_millis(1500));
        }
        let reply = load("stocks", &feeds::quote_url(&symbol, &key), wanted)?;
        let quote = match feeds::read_quote(&reply) {
            Reading::Quote(quote) => Some(quote),
            Reading::Unknown => None,
            Reading::Limit => {
                crate::log("widgets, stocks: too many requests");
                return Err(REFUSED);
            }
        };
        quotes.push((symbol, quote));
    }
    Ok(Answer::Stocks(quotes))
}

/// The time of the way there and back, `None` without a reply.
// shortcut: IPv4 only, add Icmp6SendEcho2 if someone wants to test an address without IPv4
fn ping(host: &str) -> Result<Option<u32>> {
    // A name that is not found is also a machine that does not reply.
    let Some(address) = (host, 0).to_socket_addrs().ok().and_then(|mut all| {
        all.find_map(|a| match a {
            SocketAddr::V4(a) => Some(u32::from_ne_bytes(a.ip().octets())),
            SocketAddr::V6(_) => None,
        })
    }) else {
        return Ok(None);
    };
    const DATA: [u8; 32] = [b'i'; 32];
    // One reply, what was sent, and the 8 bytes of an error, in a buffer aligned for the reply.
    let mut buffer = [ICMP_ECHO_REPLY::default(); 4];
    // SAFETY: the buffers outlive the call, which waits for the reply, and have the sizes given.
    unsafe {
        let handle = IcmpCreateFile()?;
        let count = IcmpSendEcho(
            handle,
            address,
            DATA.as_ptr().cast(),
            DATA.len() as u16,
            None,
            buffer.as_mut_ptr().cast(),
            size_of_val(&buffer) as u32,
            2_000,
        );
        let _ = IcmpCloseHandle(handle);
        let reply = &buffer[0];
        Ok((count > 0 && reply.Status == IP_SUCCESS).then_some(reply.RoundTripTime))
    }
}

fn site(url: &str, wanted: &dyn Fn() -> bool) -> Option<(u32, u32)> {
    let begun = Instant::now();
    let mut status = net::request("HEAD", url, "", &[], wanted).ok()?.status;
    // Some servers only know how to send the whole page.
    if matches!(status, 405 | 501) {
        status = net::get(url, wanted).ok()?.status;
    }
    Some((status, begun.elapsed().as_millis() as u32))
}

fn disks(fr: bool) -> Vec<Row> {
    let mut rows = Vec::new();
    let present = unsafe { GetLogicalDrives() };
    for letter in (0..26u8).filter(|i| present >> i & 1 == 1) {
        let name = format!("{}:", (b'A' + letter) as char);
        let root = HSTRING::from(format!("{name}\\"));
        // Only the disks inside the PC: a network one could answer after minutes.
        const DRIVE_FIXED: u32 = 3;
        if unsafe { GetDriveTypeW(&root) } != DRIVE_FIXED {
            continue;
        }
        let (mut free, mut total) = (0, 0);
        let read = unsafe { GetDiskFreeSpaceExW(&root, Some(&mut free), Some(&mut total), None) };
        if read.is_err() || total == 0 {
            continue;
        }
        let giga = free >> 30;
        rows.push(Row {
            label: name,
            value: if fr {
                format!("{giga} Go libres")
            } else {
                format!("{giga} GB free")
            },
            gauge: Some(1.0 - (free as f64 / total as f64) as f32),
        });
    }
    rows
}

/// Bluetooth LE devices that publish the standard battery service.
// shortcut: older headsets tell their battery to Windows only, through no public interface, look
// again if Microsoft documents one
fn bluetooth() -> Result<Vec<Row>> {
    let filter = GattDeviceService::GetDeviceSelectorFromUuid(GattServiceUuids::Battery()?)?;
    let services = DeviceInformation::FindAllAsyncAqsFilter(&filter)?.join()?;
    let level = |id: &HSTRING| -> Result<u8> {
        let service = GattDeviceService::FromIdAsync(id)?.join()?;
        let kind = GattCharacteristicUuids::BatteryLevel()?;
        let found = service.GetCharacteristicsForUuidAsync(kind)?.join()?;
        let read = found.Characteristics()?.GetAt(0)?;
        let read = read
            .ReadValueWithCacheModeAsync(BluetoothCacheMode::Uncached)?
            .join()?;
        DataReader::FromBuffer(&read.Value()?)?.ReadByte()
    };
    let mut rows = Vec::new();
    for info in services.into_iter().take(8) {
        // A device that is off or away is simply not shown.
        if let Ok(level) = level(&info.Id()?) {
            rows.push(Row {
                label: info.Name()?.to_string_lossy(),
                value: format!("{} %", level.min(100)),
                gauge: Some(level.min(100) as f32 / 100.0),
            });
        }
    }
    Ok(rows)
}

/// In the order of their names.
fn photos(folder: &Path) -> Result<Vec<PathBuf>> {
    let known = |path: &Path| {
        let kind = path.extension().and_then(|e| e.to_str());
        kind.is_some_and(|k| {
            let kinds = [
                "jpg", "jpeg", "png", "bmp", "gif", "webp", "heic", "tif", "tiff",
            ];
            kinds.contains(&k.to_lowercase().as_str())
        })
    };
    // shortcut: folders inside this one are not looked into, do it if users ask
    let files = std::fs::read_dir(folder)?.take(50_000).flatten();
    let mut files: Vec<PathBuf> = files.map(|f| f.path()).filter(|p| known(p)).collect();
    files.sort();
    Ok(files)
}

fn read_photo(path: &Path, side: f64) -> Result<Arc<Picture>> {
    let file = HSTRING::from(path);
    unsafe {
        let wic: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let cache = WICDecodeMetadataCacheOnDemand;
        let decoder = wic.CreateDecoderFromFilename(&file, None, GENERIC_READ, cache)?;
        shrink(&wic, &decoder, side)
    }
}

/// The first six that can be read.
fn faces(folder: &Path) -> Result<Answer> {
    let files = photos(folder)?.into_iter().take(12);
    let read = files.filter_map(|f| read_photo(&f, 240.0).ok());
    Ok(Answer::Pictures(read.take(6).collect()))
}

fn photo(folder: &Path, nth: usize) -> Result<Answer> {
    let files = photos(folder)?;
    if files.is_empty() {
        return Ok(Answer::Rows(Vec::new()));
    }
    // One that cannot be read leaves its turn to the next.
    let mut last = Error::from(E_INVALIDARG);
    for i in 0..files.len().min(5) {
        match read_photo(&files[nth.wrapping_add(i) % files.len()], 800.0) {
            Ok(picture) => return Ok(Answer::Picture(picture)),
            Err(e) => last = e,
        }
    }
    Err(last)
}

fn cover(bytes: &[u8]) -> Result<Answer> {
    unsafe {
        let wic: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = SHCreateMemStream(Some(bytes)).ok_or_else(Error::from_thread)?;
        let cache = WICDecodeMetadataCacheOnDemand;
        let decoder = wic.CreateDecoderFromStream(&stream, std::ptr::null(), cache)?;
        shrink(&wic, &decoder, 360.0).map(Answer::Picture)
    }
}

/// The pixels of a picture, no larger than a widget needs on a screen at 250 %: `side` is the least
/// of its shorter side.
fn shrink(
    wic: &IWICImagingFactory,
    decoder: &IWICBitmapDecoder,
    side: f64,
) -> Result<Arc<Picture>> {
    unsafe {
        let frame = decoder.GetFrame(0)?;
        let (mut w, mut h) = (0, 0);
        frame.GetSize(&mut w, &mut h)?;
        if w == 0 || h == 0 || w as u64 * h as u64 > 400_000_000 {
            return Err(E_INVALIDARG.into());
        }
        // The shorter side fills the widget: the longer one is cut.
        let ratio = (side / w.min(h) as f64).min(1.0);
        let small = |length: u32| ((length as f64 * ratio) as u32).clamp(1, 4 * side as u32);
        let scaler = wic.CreateBitmapScaler()?;
        scaler.Initialize(&frame, small(w), small(h), WICBitmapInterpolationModeFant)?;
        let pixels = wic.CreateFormatConverter()?;
        pixels.Initialize(
            &scaler,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )?;
        // Phones keep photos as the sensor saw them, with the way to turn them.
        // shortcut: mirrored pictures, which cameras do not make, stay mirrored
        let turn = || -> Result<u16> {
            let mut value = PROPVARIANT::default();
            frame
                .GetMetadataQueryReader()?
                .GetMetadataByName(w!("System.Photo.Orientation"), &mut value)?;
            u16::try_from(&value)
        };
        let turn = match turn() {
            Ok(3) => WICBitmapTransformRotate180,
            Ok(6) => WICBitmapTransformRotate90,
            Ok(8) => WICBitmapTransformRotate270,
            _ => WICBitmapTransformRotate0,
        };
        // Kept in memory first: turning reads the lines out of order.
        let whole = wic.CreateBitmapFromSource(&pixels, WICBitmapCacheOnLoad)?;
        let turned = wic.CreateBitmapFlipRotator()?;
        turned.Initialize(&whole, turn)?;
        turned.GetSize(&mut w, &mut h)?;
        let mut pixels = vec![0; w as usize * h as usize * 4];
        turned.CopyPixels(std::ptr::null(), w * 4, &mut pixels)?;
        Ok(Arc::new(Picture { w, h, pixels }))
    }
}
