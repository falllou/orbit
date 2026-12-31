//! The tab of the notifications: which one of a pile is on top, and the one that is unfolded.

use crate::notifications::{Notification, by_app};
use crate::when;

/// Characters of a message that are laid out. Windows limits a whole notification to 5 KB, but
/// what it hands over comes from any app.
const MAX_TEXT: usize = 4000;

/// A notification on top of the pile of its app: the `at`th of `of`, from 0.
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub notice: Notification,
    pub at: usize,
    pub of: usize,
}

impl Shown {
    /// "2/5" once the pile was turned, "5" before, nothing for one alone.
    pub fn place(&self) -> String {
        match (self.at, self.of) {
            (_, 1) => String::new(),
            (0, of) => of.to_string(),
            (at, of) => format!("{}/{of}", at + 1),
        }
    }

    /// The whole message, and how many UTF-16 units of it are the title.
    pub fn text(&self) -> (String, usize) {
        let n = &self.notice;
        let all = [&*n.title, &*n.body].into_iter().filter(|t| !t.is_empty());
        let text = all.collect::<Vec<_>>().join("\n");
        let text: String = text.chars().take(MAX_TEXT).collect();
        let title = n.title.encode_utf16().count();
        let title = title.min(text.encode_utf16().count());
        (text, title)
    }
}

/// What the user did with the piles since the tab opened. By identifier: the list may change.
#[derive(Default)]
pub struct Piles {
    /// Those brought on top of their pile.
    top: Vec<u32>,
    open: Option<u32>,
    /// First visible line of the unfolded message.
    pub line: usize,
}

impl Piles {
    /// One per app, from a list sorted newest first.
    pub fn shown(&self, list: &[Notification]) -> Vec<Shown> {
        let piles = by_app(list).into_iter();
        piles
            .map(|p| {
                let at = p.iter().position(|n| self.top.contains(&n.id)).unwrap_or(0);
                Shown {
                    notice: p[at].clone(),
                    at,
                    of: p.len(),
                }
            })
            .collect()
    }

    pub fn unfolded(&self, list: &[Notification]) -> Option<Shown> {
        let open = self.open?;
        self.shown(list).into_iter().find(|s| s.notice.id == open)
    }

    pub fn unfold(&mut self, id: u32) {
        // Kept on top: a newer one of the same app would take its place.
        self.top.push(id);
        self.open = Some(id);
        self.line = 0;
    }

    pub fn fold(&mut self) {
        self.open = None;
    }

    /// Shows the older (`down`) or newer neighbour of `id` in its pile. False at the end of it.
    pub fn turn(&mut self, list: &[Notification], id: u32, down: bool) -> bool {
        let piles = by_app(list);
        let Some(pile) = piles.iter().find(|p| p.iter().any(|n| n.id == id)) else {
            return false;
        };
        let at = pile.iter().position(|n| n.id == id).unwrap_or(0);
        let next = if down {
            Some(at + 1)
        } else {
            at.checked_sub(1)
        };
        let Some(next) = next.and_then(|i| pile.get(i)) else {
            return false;
        };
        self.top.retain(|t| pile.iter().all(|n| n.id != *t));
        self.top.push(next.id);
        if self.open == Some(id) {
            self.open = Some(next.id);
            self.line = 0;
        }
        true
    }
}

/// When it came: "14:05" or "Hier 14:05", or how long ago. Both are UTC seconds.
pub fn time(utc: i64, now: i64, ago: bool, offset: impl Fn(i64) -> i64, french: bool) -> String {
    if !ago {
        return when::moment(utc + offset(utc), now + offset(now), french);
    }
    let seconds = now.saturating_sub(utc).max(0);
    match (seconds, french) {
        (..60, true) => "à l'instant".into(),
        (..60, false) => "now".into(),
        (..3600, _) => format!("{} min", seconds / 60),
        (..when::DAY, _) => format!("{} h", seconds / 3600),
        (_, true) => format!("{} j", seconds / when::DAY),
        (_, false) => format!("{} d", seconds / when::DAY),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::when::tests::{at, paris};

    fn list() -> Vec<Notification> {
        let one = |id, app: &str| Notification {
            id,
            app_id: app.into(),
            title: format!("t{id}"),
            ..Default::default()
        };
        vec![
            one(9, "mail"),
            one(8, "chat"),
            one(7, "mail"),
            one(6, "mail"),
        ]
    }

    fn tops(p: &Piles, list: &[Notification]) -> Vec<(u32, String)> {
        let all = p.shown(list).into_iter();
        all.map(|s| (s.notice.id, s.place())).collect()
    }

    #[test]
    fn the_wheel_turns_a_pile_and_stops_at_its_ends() {
        let (mut p, list) = (Piles::default(), list());
        assert_eq!(tops(&p, &list), [(9, "3".into()), (8, "".into())]);
        assert!(!p.turn(&list, 9, false));
        assert!(p.turn(&list, 9, true) && p.turn(&list, 7, true));
        assert_eq!(tops(&p, &list), [(6, "3/3".into()), (8, "".into())]);
        assert!(!p.turn(&list, 6, true));
        assert!(!p.turn(&list, 8, true) && !p.turn(&list, 99, true));
        assert!(p.turn(&list, 6, false));
        assert_eq!(tops(&p, &list)[0], (7, "2/3".into()));
    }

    #[test]
    fn an_unfolded_one_stays_until_it_is_gone() {
        let (mut p, mut list) = (Piles::default(), list());
        p.unfold(9);
        p.line = 4;
        // A newer one of the same app does not replace what is being read.
        list.insert(
            0,
            Notification {
                id: 10,
                ..list[0].clone()
            },
        );
        assert_eq!(p.unfolded(&list).unwrap().notice.id, 9);
        assert!(p.turn(&list, 9, true));
        assert_eq!((p.unfolded(&list).unwrap().notice.id, p.line), (7, 0));
        list.retain(|n| n.id != 7);
        assert_eq!(p.unfolded(&list), None);
        assert_eq!(p.shown(&list)[0].notice.id, 10);
    }

    #[test]
    fn a_message_is_whole_but_bounded() {
        let text = |title: &str, body: &str| {
            let notice = Notification {
                title: title.into(),
                body: body.into(),
                ..Default::default()
            };
            Shown {
                notice,
                at: 0,
                of: 1,
            }
            .text()
        };
        assert_eq!(text("é😀", "a\nb"), ("é😀\na\nb".into(), 3));
        assert_eq!(text("", "a"), ("a".into(), 0));
        let (long, title) = text(&"x".repeat(9000), "y");
        assert_eq!((long.len(), title), (MAX_TEXT, MAX_TEXT));
    }

    #[test]
    fn times() {
        let now = at(2026, 12, 28, 10, 0);
        let say = |utc, ago| time(utc, now, ago, paris, true);
        assert_eq!(say(now - 7200, false), "09:00");
        assert_eq!(say(now - 86_400, false), "Hier 11:00");
        assert_eq!(say(now + 5, true), "à l'instant");
        assert_eq!(say(now - 3599, true), "59 min");
        assert_eq!(say(now - 7300, true), "2 h");
        assert_eq!(say(now - 90_000, true), "1 j");
        assert_eq!(say(i64::MIN, true).chars().last(), Some('j'));
    }
}
