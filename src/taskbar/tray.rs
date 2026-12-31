//! The notification area, without Windows: what programs say about their icons, what a click sends
//! them, and where the icons go in our panel. The bytes come from any program: nothing of them is
//! trusted.

use crate::logic::Rect;

/// Starts each message about an icon.
const SIGNATURE: u32 = 0x3475_3423;
/// Where the NOTIFYICONDATAW starts. Its handles take 32 bits, whatever the program is.
const DATA: usize = 8;
const TIP: usize = 128;
/// Of all programs together.
pub const MOST: usize = 256;

/// Which icon. A program names it by its window and a number, or by a GUID.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Key {
    pub window: u32,
    pub id: u32,
    pub guid: Option<[u8; 16]>,
}

impl Key {
    pub fn same(&self, other: &Key) -> bool {
        match (self.guid, other.guid) {
            (Some(a), Some(b)) => a == b,
            // A program that is refused its GUID tries again without.
            _ => (self.window, self.id) == (other.window, other.id),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Add,
    Modify,
    Delete,
    Focus,
    Version,
}

/// One message of a program. `None` is what it leaves as it is.
#[derive(Clone, Debug, PartialEq)]
pub struct Ask {
    pub action: Action,
    pub key: Key,
    callback: Option<u32>,
    /// The handle of the icon, 0 for none.
    pub icon: Option<u32>,
    tip: Option<String>,
    hidden: Option<bool>,
    version: u32,
}

fn number(bytes: &[u8], at: usize) -> Option<u32> {
    let four = bytes.get(at..at + 4)?;
    Some(u32::from_le_bytes(four.try_into().ok()?))
}

fn guid(bytes: &[u8], at: usize) -> Option<[u8; 16]> {
    let guid: [u8; 16] = bytes.get(at..at + 16)?.try_into().ok()?;
    (guid != [0; 16]).then_some(guid)
}

/// Reads what `Shell_NotifyIcon` sends. `None` for anything else, or without its first fields.
pub fn parse(bytes: &[u8]) -> Option<Ask> {
    const MESSAGE: u32 = 1;
    const ICON: u32 = 2;
    const TEXT: u32 = 4;
    const STATE: u32 = 8;
    const GUID: u32 = 0x20;
    const HIDDEN: u32 = 1;
    if number(bytes, 0)? != SIGNATURE {
        return None;
    }
    let action = match number(bytes, 4)? {
        0 => Action::Add,
        1 => Action::Modify,
        2 => Action::Delete,
        3 => Action::Focus,
        4 => Action::Version,
        _ => return None,
    };
    let field = |at| number(bytes, DATA + at);
    let flags = field(12)?;
    let given = |flag, at| (flags & flag != 0).then(|| field(at)).flatten();
    let tip = || {
        let units = bytes.get(DATA + 24..DATA + 24 + 2 * TIP)?;
        let units = units.as_chunks().0.iter().map(|u| u16::from_le_bytes(*u));
        let units: Vec<u16> = units.take_while(|u| *u != 0).collect();
        Some(String::from_utf16_lossy(&units).trim().to_string())
    };
    let mask = given(STATE, 284).unwrap_or(0);
    Some(Ask {
        action,
        key: Key {
            window: field(4)?,
            id: field(8)?,
            guid: (flags & GUID != 0)
                .then(|| guid(bytes, DATA + 936))
                .flatten(),
        },
        callback: given(MESSAGE, 16),
        icon: given(ICON, 20),
        tip: (flags & TEXT != 0).then(tip).flatten(),
        hidden: given(STATE, 280)
            .filter(|_| mask & HIDDEN != 0)
            .map(|s| s & HIDDEN != 0),
        version: field(800).unwrap_or(0),
    })
}

/// Reads what `Shell_NotifyIconGetRect` sends: which icon, and whether its size is asked and not
/// its corner.
pub fn parse_place(bytes: &[u8]) -> Option<(Key, bool)> {
    if number(bytes, 0)? != SIGNATURE {
        return None;
    }
    let size = match number(bytes, 4)? {
        1 => false,
        2 => true,
        _ => return None,
    };
    let key = Key {
        window: number(bytes, 16)?,
        id: number(bytes, 20)?,
        guid: guid(bytes, 24),
    };
    Some((key, size))
}

/// Two numbers as Windows packs them in one.
pub fn pack(low: i32, high: i32) -> u32 {
    low as u16 as u32 | (high as u16 as u32) << 16
}

#[derive(Clone, Debug)]
pub struct Entry<I> {
    pub key: Key,
    pub callback: u32,
    pub version: u32,
    pub icon: Option<I>,
    pub tip: String,
    hidden: bool,
}

impl<I> Entry<I> {
    pub fn shown(&self) -> bool {
        !self.hidden && self.icon.is_some()
    }
}

/// The icons that programs have now, in the order they came.
#[derive(Debug)]
pub struct Table<I> {
    pub entries: Vec<Entry<I>>,
}

impl<I> Default for Table<I> {
    fn default() -> Table<I> {
        Table {
            entries: Vec::new(),
        }
    }
}

impl<I> Table<I> {
    /// `taken`: the taskbar of Windows did not refuse it. `icon` is the copy of the one in `ask`.
    /// Whether something changed.
    pub fn apply(&mut self, ask: Ask, taken: bool, icon: Option<Option<I>>) -> bool {
        let at = self.entries.iter().position(|e| e.key.same(&ask.key));
        match (ask.action, at) {
            (Action::Focus, _) | (Action::Delete | Action::Version, None) => return false,
            (Action::Delete, Some(at)) => {
                self.entries.remove(at);
                return true;
            }
            (Action::Version, Some(at)) => {
                if matches!(ask.version, 0 | 3 | 4) {
                    self.entries[at].version = ask.version;
                }
                return false;
            }
            (Action::Add | Action::Modify, _) => {}
        }
        let entry = match at {
            Some(at) => &mut self.entries[at],
            None => {
                // An icon from before us, whose program did not add it again when asked.
                // shortcut: its version stays unknown, thus 0, until the program starts again. So
                // may its callback, thus 0: a click has nowhere to go then.
                let bare = ask.icon.is_none();
                if !taken || self.entries.len() >= MOST || ask.action == Action::Modify && bare {
                    return false;
                }
                self.entries.push(Entry {
                    key: ask.key,
                    callback: 0,
                    version: 0,
                    icon: None,
                    tip: String::new(),
                    hidden: false,
                });
                self.entries.last_mut().unwrap()
            }
        };
        if ask.action == Action::Add {
            entry.key = ask.key;
        }
        if let Some(callback) = ask.callback {
            entry.callback = callback;
        }
        if let Some(icon) = icon {
            entry.icon = icon;
        }
        if let Some(tip) = ask.tip {
            entry.tip = tip;
        }
        if let Some(hidden) = ask.hidden {
            entry.hidden = hidden;
        }
        true
    }
}

// ---- Clicks ----

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Click {
    /// The pointer comes over the icon: some programs refresh their tip then.
    Hover,
    Left,
    /// The second of two.
    Double,
    Right,
    Middle,
    /// Enter, and the menu key.
    Choose,
    Menu,
}

/// WPARAM and LPARAM of what the program receives, in order. `at` is the pixel of the pointer, or
/// the corner of the icon for the keyboard.
pub fn messages(click: Click, version: u32, id: u32, at: (i32, i32)) -> Vec<(usize, isize)> {
    const MOVE: u32 = 0x200;
    const LEFT: [u32; 3] = [0x201, 0x202, 0x203];
    const RIGHT: [u32; 2] = [0x204, 0x205];
    const MIDDLE: [u32; 2] = [0x207, 0x208];
    const CONTEXT: u32 = 0x7b;
    const SELECT: u32 = 0x400;
    const KEY_SELECT: u32 = 0x401;
    let modern = version >= 3;
    let mut events = match click {
        Click::Hover => vec![MOVE],
        Click::Choose if modern => vec![KEY_SELECT],
        Click::Menu if modern => vec![CONTEXT],
        Click::Left | Click::Choose => vec![LEFT[0], LEFT[1]],
        Click::Double => vec![LEFT[2], LEFT[1]],
        Click::Right | Click::Menu => RIGHT.to_vec(),
        Click::Middle => MIDDLE.to_vec(),
    };
    match click {
        Click::Left | Click::Double if modern => events.push(SELECT),
        Click::Right if modern => events.push(CONTEXT),
        _ => {}
    }
    let events = events.into_iter();
    if version == 4 {
        let at = pack(at.0, at.1) as usize;
        events
            .map(|e| (at, pack(e as i32, id as i32) as isize))
            .collect()
    } else {
        events.map(|e| (id as usize, e as isize)).collect()
    }
}

// ---- The grid ----

const PER_ROW: usize = 5;
const ROWS: usize = 8;
pub const CELL: f32 = 48.0;
const PAD: f32 = 8.0;

/// How many of `n` icons have a place, in a panel at most `room` high.
// shortcut: 40 icons at most, the later ones are left out; scroll if somebody has more.
pub fn fit(n: usize, room: f32) -> usize {
    let rows = ((room - 2.0 * PAD) / CELL).max(1.0) as usize;
    n.min(rows.min(ROWS) * PER_ROW)
}

pub fn size(n: usize) -> (f32, f32) {
    let rows = n.div_ceil(PER_ROW);
    (
        2.0 * PAD + CELL * n.min(PER_ROW) as f32,
        2.0 * PAD + CELL * rows as f32,
    )
}

pub fn cell(i: usize) -> Rect {
    Rect {
        x: PAD + CELL * (i % PER_ROW) as f32,
        y: PAD + CELL * (i / PER_ROW) as f32,
        w: CELL,
        h: CELL,
    }
}

pub fn at(n: usize, x: f32, y: f32) -> Option<usize> {
    (0..n).find(|i| cell(*i).contains(x, y))
}

/// Where an arrow leads: `by` icons along the row, or `down` rows.
pub fn step(now: Option<usize>, n: usize, by: i32, down: i32) -> Option<usize> {
    let last = n.checked_sub(1)?;
    let Some(now) = now else { return Some(0) };
    if by != 0 {
        return Some((now as i32 + by).rem_euclid(n as i32) as usize);
    }
    let to = now as i32 + down * PER_ROW as i32;
    let last_row = last / PER_ROW;
    Some(match to {
        ..0 => now,
        // The last row may be shorter.
        to if to as usize > last && now / PER_ROW < last_row => last,
        to if to as usize > last => now,
        to => to as usize,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOW: u32 = 0xfff0_1234;

    /// As the 32-bit structure is laid out.
    fn message(action: u32, id: u32, flags: u32) -> Vec<u8> {
        let mut bytes = vec![0; DATA + 956];
        for (at, value) in [
            (0, SIGNATURE),
            (4, action),
            (8, 956),
            (12, WINDOW),
            (16, id),
            (20, flags),
            (24, 0x8001),
            (28, 77),
        ] {
            put(&mut bytes, at, value);
        }
        for (i, unit) in "Tést\r\n2".encode_utf16().enumerate() {
            bytes[32 + 2 * i..][..2].copy_from_slice(&unit.to_le_bytes());
        }
        bytes
    }

    fn put(bytes: &mut [u8], at: usize, value: u32) {
        bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }

    fn apply(table: &mut Table<u32>, bytes: &[u8], taken: bool) -> bool {
        let ask = parse(bytes).unwrap();
        let icon = ask.icon.map(|i| (i != 0).then_some(i));
        table.apply(ask, taken, icon)
    }

    #[test]
    fn a_message_is_read_only_where_it_is_whole() {
        let ask = parse(&message(0, 5, 7)).unwrap();
        assert_eq!((ask.action, ask.key.window), (Action::Add, WINDOW));
        assert_eq!((ask.key.id, ask.key.guid), (5, None));
        assert_eq!((ask.callback, ask.icon), (Some(0x8001), Some(77)));
        assert_eq!(ask.tip.as_deref(), Some("Tést\r\n2"));
        assert_eq!(ask.hidden, None);
        // Only what the flags announce.
        let ask = parse(&message(1, 5, 0)).unwrap();
        assert_eq!((ask.callback, ask.icon, ask.tip), (None, None, None));

        let whole = message(0, 5, 0x3f);
        for n in 0..whole.len() {
            assert_eq!(parse(&whole[..n]).is_some(), n >= DATA + 16, "{n} bytes");
        }
        let mut long = whole.clone();
        long.resize(100_000, 0xff);
        assert_eq!(parse(&long), parse(&whole));
        let mut endless = whole.clone();
        endless[32..32 + 2 * TIP].fill(b'a');
        let tip = parse(&endless).unwrap().tip.unwrap();
        assert_eq!(tip.chars().count(), TIP);
        let mut other = whole.clone();
        other[0] = 0;
        assert_eq!(parse(&other), None);
        assert_eq!(parse(&message(9, 5, 7)), None);
    }

    #[test]
    fn icons_come_change_and_go() {
        let mut t = Table::default();
        assert!(apply(&mut t, &message(0, 1, 7), true));
        assert!(!apply(&mut t, &message(0, 2, 7), false), "refused");
        assert!(apply(&mut t, &message(0, 2, 7), true));
        assert!(apply(&mut t, &message(0, 1, 7), true), "added again");
        assert_eq!(t.entries.len(), 2);

        let mut version = message(4, 1, 0);
        put(&mut version, DATA + 800, 4);
        apply(&mut t, &version, true);
        put(&mut version, DATA + 800, 9);
        apply(&mut t, &version, true);
        assert_eq!((t.entries[0].version, t.entries[1].version), (4, 0));

        let mut hide = message(1, 1, 8);
        put(&mut hide, DATA + 280, 1);
        apply(&mut t, &hide, true);
        assert!(t.entries[0].shown(), "the mask does not name it");
        put(&mut hide, DATA + 284, 1);
        apply(&mut t, &hide, true);
        assert!(!t.entries[0].shown());
        assert_eq!(t.entries[0].tip, "Tést\r\n2", "kept");

        let mut none = message(1, 2, 2);
        put(&mut none, 28, 0);
        apply(&mut t, &none, true);
        assert!(!t.entries[1].shown());

        assert!(apply(&mut t, &message(2, 1, 0), false));
        assert!(!apply(&mut t, &message(2, 1, 0), true));
        assert_eq!(t.entries.len(), 1);
        // One that was there before us shows itself when it changes, if it says enough.
        assert!(!apply(&mut t, &message(1, 3, 4), true));
        assert!(apply(&mut t, &message(1, 3, 7), true));
        assert!(
            apply(&mut t, &message(1, 4, 6), true),
            "without its callback"
        );
        for id in 0..1000 {
            apply(&mut t, &message(0, id, 7), true);
        }
        assert_eq!(t.entries.len(), MOST);
    }

    #[test]
    fn a_guid_names_an_icon_before_its_window() {
        let named = |id, first| {
            let mut bytes = message(0, id, 0x27);
            bytes[DATA + 936] = first;
            bytes
        };
        let mut t = Table::default();
        apply(&mut t, &named(0, 1), true);
        apply(&mut t, &named(0, 2), true);
        apply(&mut t, &named(8, 1), true);
        assert_eq!(t.entries.len(), 2);
        assert_eq!(t.entries[0].key.id, 8);
        // Without its GUID, it is the same as long as the window and the number are.
        apply(&mut t, &message(0, 8, 7), true);
        assert_eq!((t.entries.len(), t.entries[0].key.guid), (2, None));
    }

    #[test]
    fn a_place_is_asked_in_two_times() {
        let mut bytes = vec![0; 40];
        for (at, value) in [(0, SIGNATURE), (4, 1), (8, 32), (16, WINDOW), (20, 9)] {
            put(&mut bytes, at, value);
        }
        let key = Key {
            window: WINDOW,
            id: 9,
            guid: None,
        };
        assert_eq!(parse_place(&bytes), Some((key, false)));
        put(&mut bytes, 4, 2);
        assert_eq!(parse_place(&bytes), Some((key, true)));
        assert_eq!(parse_place(&bytes[..20]), None);
        put(&mut bytes, 4, 3);
        assert_eq!(parse_place(&bytes), None);
        assert_eq!(pack(-1280, 40), 40 << 16 | 0xfb00);
    }

    #[test]
    fn a_click_follows_the_version_of_the_icon() {
        let at = (-10, 1060);
        assert_eq!(
            messages(Click::Left, 0, 70_000, at),
            [(70_000, 0x201), (70_000, 0x202)]
        );
        assert_eq!(
            messages(Click::Double, 0, 7, at),
            [(7, 0x203), (7, 0x202)],
            "after a first click"
        );
        assert_eq!(
            messages(Click::Right, 3, 7, at),
            [(7, 0x204), (7, 0x205), (7, 0x7b)]
        );
        assert_eq!(messages(Click::Menu, 0, 7, at), [(7, 0x204), (7, 0x205)]);
        assert_eq!(messages(Click::Choose, 0, 7, at), [(7, 0x201), (7, 0x202)]);
        assert_eq!(messages(Click::Choose, 3, 7, at), [(7, 0x401)]);
        let place = 1060 << 16 | 0xfff6;
        assert_eq!(
            messages(Click::Left, 4, 7, at),
            [
                (place, 7 << 16 | 0x201),
                (place, 7 << 16 | 0x202),
                (place, 7 << 16 | 0x400)
            ]
        );
        assert_eq!(messages(Click::Menu, 4, 7, at), [(place, 7 << 16 | 0x7b)]);
    }

    #[test]
    fn the_grid_grows_by_rows_and_stays_in_the_screen() {
        assert_eq!(size(2).0, 2.0 * PAD + 2.0 * CELL);
        assert_eq!(size(5).1, size(1).1);
        assert_eq!(size(9), (2.0 * PAD + 5.0 * CELL, 2.0 * PAD + 2.0 * CELL));
        assert_eq!((fit(9, 900.0), fit(200, 900.0)), (9, 40));
        assert_eq!((fit(200, 2.0 * CELL + 20.0), fit(9, 0.0)), (10, 5));
        for i in 0..9 {
            let r = cell(i);
            assert_eq!(at(9, r.x + 1.0, r.y + 1.0), Some(i));
        }
        assert_eq!(at(9, 1.0, 1.0), None);
        let r = cell(9);
        assert_eq!(at(9, r.x + 1.0, r.y + 1.0), None);
    }

    #[test]
    fn arrows_walk_through_the_grid() {
        assert_eq!(step(None, 0, 1, 0), None);
        assert_eq!(step(None, 9, 0, 1), Some(0));
        assert_eq!(
            (step(Some(8), 9, 1, 0), step(Some(0), 9, -1, 0)),
            (Some(0), Some(8))
        );
        assert_eq!(step(Some(1), 9, 0, 1), Some(6));
        assert_eq!(step(Some(6), 9, 0, -1), Some(1));
        assert_eq!(step(Some(4), 9, 0, 1), Some(8), "a shorter row");
        assert_eq!(
            (step(Some(7), 9, 0, 1), step(Some(3), 9, 0, -1)),
            (Some(7), Some(3))
        );
    }
}
