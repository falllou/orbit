//! How loud the PC plays, for the visualiser of the music, on its own thread while one shows.
//!
//! Reads the meter Windows keeps for its audio output: nothing is recorded.
// shortcut: hears all that the output plays, use the meter of the session of the player if other
// sounds get in the way

use crate::devices::Devices;
use crate::music::{Ear, Levels};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::{eConsole, eRender};
use windows::Win32::System::Com::*;
use windows::core::Result;

/// Between two measures, and between two pictures of them.
pub const PACE: Duration = Duration::from_millis(40);

/// Measures until it is dropped.
pub struct Sound {
    levels: Arc<Mutex<Levels>>,
    _stop: Sender<()>,
}

impl Sound {
    pub fn start() -> Sound {
        let (stop, stopped) = channel();
        let levels = Arc::new(Mutex::new(Levels::default()));
        let shared = levels.clone();
        std::thread::spawn(move || {
            if let Err(e) = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok() {
                crate::log(&format!("sound: {e}"));
                return;
            }
            if let Err(e) = run(&shared, &stopped) {
                crate::log(&format!("sound: {e}"));
            }
            // This thread comes and goes with the music.
            unsafe { CoUninitialize() };
        });
        Sound {
            levels,
            _stop: stop,
        }
    }

    pub fn levels(&self) -> Levels {
        *self.levels.lock().unwrap()
    }
}

fn open(devices: &Devices) -> Result<IAudioMeterInformation> {
    unsafe {
        let output = devices.all.GetDefaultAudioEndpoint(eRender, eConsole)?;
        output.Activate(CLSCTX_ALL, None)
    }
}

fn run(shared: &Mutex<Levels>, stopped: &Receiver<()>) -> Result<()> {
    let changed = Arc::new(AtomicBool::new(false));
    let told = changed.clone();
    let devices = Devices::watch(move || told.store(true, Relaxed))?;
    let mut ear = Ear::default();
    let mut meter = open(&devices).ok();
    let mut retry = Instant::now();
    while stopped.recv_timeout(PACE) == Err(RecvTimeoutError::Timeout) {
        // Another output was chosen, or this one went away.
        if changed.swap(false, Relaxed) || (meter.is_none() && Instant::now() >= retry) {
            meter = open(&devices).ok();
            retry = Instant::now() + Duration::from_secs(1);
        }
        let peak = meter.as_ref().map(|m| unsafe { m.GetPeakValue() });
        if let Some(Err(_)) = peak {
            meter = None;
        }
        ear.hear(peak.and_then(|p| p.ok()).unwrap_or(0.0));
        *shared.lock().unwrap() = ear.levels;
    }
    Ok(())
}

/// `--probe-sound`: measures what plays for five seconds, and what a measure costs.
pub fn probe() -> Result<()> {
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
    let devices = Devices::watch(|| {})?;
    let start = Instant::now();
    let meter = open(&devices)?;
    let opened = start.elapsed();
    let (mut peaks, mut spent) = (vec![], Duration::ZERO);
    for _ in 0..125 {
        std::thread::sleep(PACE);
        let start = Instant::now();
        peaks.push(unsafe { meter.GetPeakValue()? });
        spent += start.elapsed();
    }
    peaks.sort_by(f32::total_cmp);
    crate::log(&format!(
        "sound probe: opened in {:.1} ms, {:.1} us a measure, peaks from {:.3} to {:.3}, median {:.3}",
        opened.as_secs_f32() * 1e3,
        spent.as_secs_f32() * 1e6 / peaks.len() as f32,
        peaks[0],
        peaks[peaks.len() - 1],
        peaks[peaks.len() / 2],
    ));
    Ok(())
}
