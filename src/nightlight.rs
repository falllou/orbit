//! Windows' night light, on or off and how warm.
//!
//! There is no API for it. Windows keeps it in two registry values, in the "compact binary"
//! format of Microsoft Bond, and applies what is written there at once.
// shortcut: undocumented format, seen on Windows 11 up to build 26300. A value that does not read
// back to the very same bytes is never written: the control then disappears.

/// One field of a Bond structure, its value still encoded.
#[derive(Clone, Debug, PartialEq)]
struct Field {
    id: u16,
    kind: u8,
    value: Vec<u8>,
}

const BOOL: u8 = 2;
const UINT64: u8 = 6;
const INT16: u8 = 15;
const INT32: u8 = 16;

// Fields of the state.
const RUNNING: u16 = 0;
const CAUSE: u16 = 10;
const CHANGED: u16 = 20;
// Fields of the settings.
const KELVIN: u16 = 40;
const PREVIEW: u16 = 70;

const COLDEST: i64 = 6500;
const WARMEST: i64 = 1200;

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn take(&mut self, count: usize) -> Option<&[u8]> {
        let part = self.bytes.get(self.at..self.at.checked_add(count)?)?;
        self.at += count;
        Some(part)
    }

    fn byte(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }

    fn expect(&mut self, wanted: &[u8]) -> Option<()> {
        (self.take(wanted.len())? == wanted).then_some(())
    }

    fn varint(&mut self) -> Option<u64> {
        let mut n = 0;
        for shift in (0..64).step_by(7) {
            let b = self.byte()?;
            n |= u64::from(b & 0x7f) << shift;
            if b & 0x80 == 0 {
                return Some(n);
            }
        }
        None
    }

    fn header(&mut self) -> Option<(u16, u8)> {
        let b = self.byte()?;
        let id = match b >> 5 {
            6 => self.byte()?.into(),
            7 => u16::from_le_bytes([self.byte()?, self.byte()?]),
            id => id.into(),
        };
        Some((id, b & 31))
    }

    fn skip(&mut self, kind: u8, depth: u8) -> Option<()> {
        if depth == 0 {
            return None;
        }
        match kind {
            BOOL | 3 | 14 => _ = self.byte()?,
            4..=UINT64 | INT16..=17 => _ = self.varint()?,
            7 => _ = self.take(4)?,
            8 => _ = self.take(8)?,
            9 | 18 => {
                let unit = if kind == 9 { 1 } else { 2 };
                let len = usize::try_from(self.varint()?).ok()?;
                self.take(len.checked_mul(unit)?)?;
            }
            10 => loop {
                match self.header()?.1 {
                    0 => break,
                    1 => {}
                    kind => self.skip(kind, depth - 1)?,
                }
            },
            11..=13 => {
                let first = self.byte()?;
                let second = if kind == 13 { Some(self.byte()?) } else { None };
                // Each item takes a byte at least: a false count ends with the data.
                for _ in 0..self.varint()? {
                    self.skip(first, depth - 1)?;
                    if let Some(second) = second {
                        self.skip(second, depth - 1)?;
                    }
                }
            }
            _ => return None,
        }
        Some(())
    }
}

fn varint(mut n: u64) -> Vec<u8> {
    let mut out = Vec::new();
    while n >= 0x80 {
        out.push(n as u8 | 0x80);
        n >>= 7;
    }
    out.push(n as u8);
    out
}

/// Signed numbers are stored with their sign in the lowest bit.
fn signed(n: i64) -> Vec<u8> {
    varint(((n << 1) ^ (n >> 63)) as u64)
}

const MAGIC: [u8; 4] = [0x43, 0x42, 1, 0];
/// Around the time of the change, then the length of the content.
const BEFORE_TIME: [u8; 10] = [0x43, 0x42, 1, 0, 0x0a, 2, 1, 0, 0x2a, 6];
const AFTER_TIME: [u8; 3] = [0x2a, 0x2b, 0x0e];
/// The whole value before the first use of the night light.
const NEVER: [u8; 13] = [0x43, 0x42, 1, 0, 0x0a, 2, 1, 0, 0x2a, 0x2a, 0, 0, 0];
const END: [u8; 3] = [0, 0, 0];

#[derive(Clone, Debug, PartialEq)]
struct Record {
    /// Seconds since 1970.
    time: u64,
    fields: Vec<Field>,
}

impl Record {
    /// `None` unless every byte is understood.
    fn parse(bytes: &[u8]) -> Option<Record> {
        if bytes == NEVER {
            return Some(Record {
                time: 0,
                fields: Vec::new(),
            });
        }
        let mut r = Reader { bytes, at: 0 };
        r.expect(&BEFORE_TIME)?;
        let time = r.varint()?;
        r.expect(&AFTER_TIME)?;
        let len = usize::try_from(r.varint()?).ok()?;
        let mut content = Reader {
            bytes: r.take(len)?,
            at: 0,
        };
        content.expect(&MAGIC)?;
        let mut fields = Vec::new();
        loop {
            let (id, kind) = content.header()?;
            if kind == 0 {
                break;
            }
            let start = content.at;
            content.skip(kind, 16)?;
            let value = content.bytes[start..content.at].to_vec();
            fields.push(Field { id, kind, value });
        }
        let record = Record { time, fields };
        (record.bytes() == bytes).then_some(record)
    }

    fn bytes(&self) -> Vec<u8> {
        let mut content = MAGIC.to_vec();
        for f in &self.fields {
            match f.id {
                0..=5 => content.push((f.id as u8) << 5 | f.kind),
                6..=255 => content.extend([6 << 5 | f.kind, f.id as u8]),
                _ => {
                    content.push(7 << 5 | f.kind);
                    content.extend(f.id.to_le_bytes());
                }
            }
            content.extend(&f.value);
        }
        content.push(0);
        [
            &BEFORE_TIME[..],
            &varint(self.time),
            &AFTER_TIME,
            &varint(content.len() as u64),
            &content,
            &END,
        ]
        .concat()
    }

    fn get(&self, id: u16) -> Option<&Field> {
        self.fields.iter().find(|f| f.id == id)
    }

    fn set(&mut self, id: u16, new: Option<(u8, Vec<u8>)>) {
        self.fields.retain(|f| f.id != id);
        if let Some((kind, value)) = new {
            let at = self.fields.partition_point(|f| f.id < id);
            self.fields.insert(at, Field { id, kind, value });
        }
    }

    /// Windows ignores a change that is not later than the previous one.
    fn stamp(&mut self, now: u64) {
        self.time = now.max(self.time.saturating_add(2));
    }

    /// For the state. `None`: not something this code knows.
    fn is_on(&self) -> Option<bool> {
        match self.get(RUNNING) {
            None => Some(false),
            Some(f) if f.kind == INT32 && f.value == signed(0) => Some(true),
            Some(f) if f.kind == INT32 && f.value == signed(1) => Some(false),
            Some(_) => None,
        }
    }

    /// `now` in 100 ns since 1601: Windows undoes a change that comes from the future.
    fn turn(&mut self, on: bool, now: u64) {
        self.set(RUNNING, on.then(|| (INT32, signed(0))));
        // By hand, not by the schedule.
        self.set(CAUSE, Some((INT32, signed(1))));
        self.set(CHANGED, Some((UINT64, varint(now))));
    }

    /// For the settings, 0 to 100.
    fn strength(&self) -> Option<u8> {
        let f = self.get(KELVIN).filter(|f| f.kind == INT16)?;
        let raw = Reader {
            bytes: &f.value,
            at: 0,
        }
        .varint()?;
        let kelvin = (raw >> 1) as i64 ^ -((raw & 1) as i64);
        let kelvin = kelvin.clamp(WARMEST, COLDEST);
        Some(((COLDEST - kelvin) * 100).div_euclid(COLDEST - WARMEST) as u8)
    }

    fn set_strength(&mut self, percent: u8, preview: bool) {
        let kelvin = COLDEST - (COLDEST - WARMEST) * i64::from(percent.min(100)) / 100;
        self.set(KELVIN, Some((INT16, signed(kelvin))));
        self.preview(preview);
    }

    fn preview(&mut self, on: bool) {
        self.set(PREVIEW, on.then(|| (BOOL, vec![1])));
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NightLight {
    pub on: bool,
    /// 0 to 100, `None` when Windows keeps it in an unknown form.
    pub strength: Option<u8>,
}

#[cfg(windows)]
pub use win::*;

#[cfg(windows)]
mod win {
    use super::*;
    use std::time::Duration;
    use windows::Win32::System::Registry::*;
    use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
    use windows::core::{HSTRING, PCWSTR, w};

    pub const STATE: &str = r"Software\Microsoft\Windows\CurrentVersion\CloudStore\Store\DefaultAccount\Current\default$windows.data.bluelightreduction.bluelightreductionstate\windows.data.bluelightreduction.bluelightreductionstate";
    pub const SETTINGS: &str = r"Software\Microsoft\Windows\CurrentVersion\CloudStore\Store\DefaultAccount\Current\default$windows.data.bluelightreduction.settings\windows.data.bluelightreduction.settings";
    const VALUE: PCWSTR = w!("Data");

    fn load(key: &str) -> Option<Record> {
        // Real values take about 60 bytes.
        let mut bytes = [0u8; 1024];
        let mut size = bytes.len() as u32;
        unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                &HSTRING::from(key),
                VALUE,
                RRF_RT_REG_BINARY,
                None,
                Some(bytes.as_mut_ptr().cast()),
                Some(&mut size),
            )
        }
        .ok()
        .ok()?;
        Record::parse(&bytes[..size as usize])
    }

    fn save(key: &str, mut record: Record) -> bool {
        record.stamp(now() / 10_000_000 - 11_644_473_600);
        let bytes = record.bytes();
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                &HSTRING::from(key),
                VALUE,
                REG_BINARY.0,
                Some(bytes.as_ptr().cast()),
                bytes.len() as u32,
            )
        }
        .is_ok()
    }

    fn now() -> u64 {
        let t = unsafe { GetSystemTimeAsFileTime() };
        u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime)
    }

    /// `None` when Windows keeps it in an unknown form.
    pub fn read() -> Option<NightLight> {
        Some(NightLight {
            on: load(STATE)?.is_on()?,
            strength: load(SETTINGS).and_then(|s| s.strength()),
        })
    }

    pub fn turn(on: bool) -> bool {
        match load(STATE) {
            Some(mut state) if state.is_on().is_some() => {
                state.turn(on, now());
                save(STATE, state)
            }
            _ => false,
        }
    }

    /// Takes 50 ms while the night light is on.
    pub fn set_strength(percent: u8) -> bool {
        let Some(mut settings) = load(SETTINGS).filter(|s| s.strength().is_some()) else {
            return false;
        };
        // Windows shows the new colour for sure only during a preview, as its own slider does.
        let on = read().is_some_and(|n| n.on);
        settings.set_strength(percent, on);
        let saved = save(SETTINGS, settings);
        if on && saved {
            std::thread::sleep(Duration::from_millis(50));
            if let Some(mut settings) = load(SETTINGS) {
                settings.preview(false);
                return save(SETTINGS, settings);
            }
        }
        saved
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        s.split_whitespace()
            .map(|b| u8::from_str_radix(b, 16).unwrap())
            .collect()
    }

    fn on() -> Vec<u8> {
        hex(
            "43 42 01 00 0A 02 01 00 2A 06 B7 A8 94 FA 05 2A 2B 0E 15 43 42 01 00 10 00 D0 0A 02 \
             C6 14 D0 BC E4 8F D3 C6 90 EB 01 00 00 00 00",
        )
    }

    fn settings() -> Vec<u8> {
        hex(
            "43 42 01 00 0A 02 01 00 2A 06 EC A0 F4 BE 06 2A 2B 0E 26 43 42 01 00 02 01 C2 0A 00 \
             CA 14 0E 01 2E 0F 00 CA 1E 00 CF 28 CC 2B CA 32 0E 13 2E 17 00 CA 3C 0E 07 2E 0C 00 \
             00 00 00 00",
        )
    }

    #[test]
    fn state_is_read_and_turned() {
        let mut r = Record::parse(&on()).unwrap();
        assert_eq!(r.is_on(), Some(true));
        let changed = r.get(CHANGED).unwrap().value.clone();
        let time = Reader {
            bytes: &changed,
            at: 0,
        }
        .varint()
        .unwrap();
        r.turn(false, time);
        let off = Record::parse(&r.bytes()).unwrap();
        assert_eq!(off.is_on(), Some(false));
        assert_eq!(r.bytes().len(), on().len() - 2);
        r.turn(true, time);
        assert_eq!(r.bytes(), on(), "back to the same bytes");
    }

    #[test]
    fn night_light_never_used_is_off() {
        let mut r = Record::parse(&NEVER).unwrap();
        assert_eq!((r.is_on(), r.strength()), (Some(false), None));
        r.turn(true, 5);
        r.stamp(100);
        let on = Record::parse(&r.bytes()).unwrap();
        assert_eq!((on.is_on(), on.time), (Some(true), 100));
    }

    #[test]
    fn a_schedule_leaves_no_cause() {
        let mut r = Record::parse(&on()).unwrap();
        r.set(CAUSE, None);
        let mut r = Record::parse(&r.bytes()).unwrap();
        assert_eq!(r.is_on(), Some(true));
        r.turn(false, 1);
        assert_eq!(r.get(CAUSE).unwrap().value, [2]);
    }

    #[test]
    fn strength_keeps_the_schedule() {
        let mut r = Record::parse(&settings()).unwrap();
        assert_eq!(r.strength(), Some(70), "2790 K");
        r.set_strength(100, true);
        assert_eq!(r.get(KELVIN).unwrap().value, signed(1200));
        assert!(r.get(PREVIEW).is_some());
        let mut r = Record::parse(&r.bytes()).unwrap();
        r.set_strength(0, false);
        assert_eq!(r.strength(), Some(0));
        r.set(KELVIN, Some((INT16, signed(2790))));
        assert_eq!(r.bytes(), settings());
        for percent in 0..=100 {
            r.set_strength(percent, false);
            assert_eq!(r.strength(), Some(percent));
        }
    }

    #[test]
    fn time_always_advances() {
        let mut r = Record::parse(&on()).unwrap();
        let before = r.time;
        r.stamp(5);
        assert_eq!(r.time, before + 2);
        r.stamp(before + 100);
        assert_eq!(r.time, before + 100);
    }

    #[test]
    fn unknown_forms_are_refused() {
        for data in [on(), settings()] {
            for len in 0..data.len() {
                assert_eq!(Record::parse(&data[..len]), None, "cut at {len}");
            }
            let mut longer = data.clone();
            longer.push(0);
            assert_eq!(Record::parse(&longer), None);
            // Any changed byte gives a refusal or something that reads back the same: no panic.
            for i in 0..data.len() {
                for b in 0..=255 {
                    let mut odd = data.clone();
                    odd[i] = b;
                    if let Some(r) = Record::parse(&odd) {
                        assert_eq!(r.bytes(), odd);
                        r.is_on();
                        r.strength();
                    }
                }
            }
        }
        let mut odd = Record::parse(&on()).unwrap();
        odd.set(RUNNING, Some((INT32, signed(7))));
        assert_eq!(odd.is_on(), None);
    }

    #[test]
    fn deep_and_endless_lists_end() {
        // A list of lists of lists, and one that claims far more items than there is data.
        for value in [vec![11u8; 64], [vec![2], vec![0xff; 9], vec![1]].concat()] {
            let bytes = &value[..];
            assert_eq!(Reader { bytes, at: 0 }.skip(11, 16), None);
        }
    }
}
