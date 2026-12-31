//! Where widgets go. Everything is in pixels of the desktop, tested without a screen.

use crate::logic::Rect;

/// Room kept between widgets, and around them, in units of `Canvas`.
pub const GAP: f32 = 8.0;
/// A dragged edge this close to another one jumps to it.
const REACH: f32 = 12.0;

/// The part of a screen the taskbar leaves free.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Screen {
    pub work: Rect,
    /// Pixels for one unit of `Canvas`.
    pub scale: f32,
}

pub fn overlap(a: &Rect, b: &Rect) -> bool {
    a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
}

/// The screen holding the most of `r`, the first one (the main one) when none does.
pub fn screen_of(r: &Rect, screens: &[Screen]) -> Option<Screen> {
    let shared = |s: &Screen| {
        let w = (r.x + r.w).min(s.work.x + s.work.w) - r.x.max(s.work.x);
        let h = (r.y + r.h).min(s.work.y + s.work.h) - r.y.max(s.work.y);
        w.max(0.0) * h.max(0.0)
    };
    let mut best = *screens.first()?;
    for s in &screens[1..] {
        if shared(s) > shared(&best) {
            best = *s;
        }
    }
    Some(best)
}

/// Whole inside the screen, or at its corner when larger than it.
pub fn inside(r: Rect, work: &Rect) -> Rect {
    Rect {
        x: r.x.min(work.x + work.w - r.w).max(work.x),
        y: r.y.min(work.y + work.h - r.h).max(work.y),
        ..r
    }
}

/// Where a dragged widget lands: along the edges of the screen and of the other widgets.
pub fn snap(r: Rect, others: &[Rect], screen: &Screen) -> Rect {
    let (gap, reach) = (GAP * screen.scale, REACH * screen.scale);
    let axis = |at: f32, size: f32, start: f32, end: f32, others: &[(f32, f32)]| {
        let mut spots = vec![start + gap, end - gap - size];
        for (from, length) in others {
            let to = from + length;
            spots.extend([to + gap, from - gap - size, *from, to - size]);
        }
        let near = spots.into_iter().min_by(|a, b| {
            let far = |spot: &f32| (spot - at).abs();
            far(a).total_cmp(&far(b))
        });
        near.filter(|spot| (spot - at).abs() <= reach).unwrap_or(at)
    };
    let (work, room) = (screen.work, reach + gap);
    let beside = |o: &&Rect| o.y < r.y + r.h + room && r.y < o.y + o.h + room;
    let above = |o: &&Rect| o.x < r.x + r.w + room && r.x < o.x + o.w + room;
    let xs: Vec<_> = others.iter().filter(beside).map(|o| (o.x, o.w)).collect();
    let ys: Vec<_> = others.iter().filter(above).map(|o| (o.y, o.h)).collect();
    let x = axis(r.x, r.w, work.x, work.x + work.w, &xs);
    let y = axis(r.y, r.h, work.y, work.y + work.h, &ys);
    inside(Rect { x, y, ..r }, &work)
}

/// A free place for a new widget, from the top right corner, where few desktop icons are.
pub fn free_spot(w: f32, h: f32, others: &[Rect], screen: &Screen) -> Rect {
    let (work, gap) = (screen.work, GAP * screen.scale);
    let step = 20.0 * screen.scale;
    let first = Rect {
        x: work.x + work.w - gap - w,
        y: work.y + gap,
        w,
        h,
    };
    let mut r = first;
    while r.x >= work.x {
        while r.y + h <= work.y + work.h {
            if !others.iter().any(|o| overlap(o, &r)) {
                let near = snap(r, others, screen);
                // Along one widget may be over another.
                let free = !others.iter().any(|o| overlap(o, &near));
                return if free { near } else { r };
            }
            r.y += step;
        }
        r.y = first.y;
        r.x -= step;
    }
    inside(first, &work)
}

/// The place of a saved widget on the screens there are now. One whose screen is gone comes to
/// the closest free place, without forgetting where it was.
pub fn shown_at(saved: Rect, others: &[Rect], screens: &[Screen]) -> Rect {
    let Some(screen) = screen_of(&saved, screens) else {
        return saved;
    };
    let r = inside(saved, &screen.work);
    if r != saved && others.iter().any(|o| overlap(o, &r)) {
        return free_spot(r.w, r.h, others, &screen);
    }
    r
}

/// Do these windows, together, hide all of `r`?
pub fn hidden(r: Rect, windows: &[Rect]) -> bool {
    let mut left = vec![r];
    for w in windows {
        left = left.iter().flat_map(|r| minus(r, w)).collect();
        if left.is_empty() {
            return true;
        }
        // Many small windows: not worth more work, it is drawn as if seen.
        if left.len() > 100 {
            return false;
        }
    }
    false
}

/// What is left of `r` around `hole`.
fn minus(r: &Rect, hole: &Rect) -> Vec<Rect> {
    if !overlap(r, hole) {
        return vec![*r];
    }
    let (right, bottom) = (r.x + r.w, r.y + r.h);
    let (top, low) = (r.y.max(hole.y), bottom.min(hole.y + hole.h));
    let part = |x: f32, y: f32, to_x: f32, to_y: f32| Rect {
        x,
        y,
        w: to_x - x,
        h: to_y - y,
    };
    let mut parts = vec![
        part(r.x, r.y, right, top),
        part(r.x, low, right, bottom),
        part(r.x, top, hole.x, low),
        part(hole.x + hole.w, top, right, low),
    ];
    parts.retain(|p| p.w > 0.0 && p.h > 0.0);
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { x, y, w, h }
    }

    const MAIN: Screen = Screen {
        work: rect(0.0, 0.0, 1920.0, 1040.0),
        scale: 1.0,
    };
    const LEFT: Screen = Screen {
        work: rect(-2560.0, 0.0, 2560.0, 1400.0),
        scale: 1.5,
    };

    fn at(r: Rect) -> (f32, f32) {
        (r.x, r.y)
    }

    #[test]
    fn a_drag_sticks_to_edges_and_neighbours() {
        let r = |x, y| rect(x, y, 150.0, 150.0);
        assert_eq!(at(snap(r(15.0, 500.0), &[], &MAIN)), (8.0, 500.0));
        assert_eq!(at(snap(r(1770.0, 885.0), &[], &MAIN)), (1762.0, 882.0));
        assert_eq!(at(snap(r(900.0, -80.0), &[], &MAIN)), (900.0, 0.0));
        let other = [r(400.0, 400.0)];
        // Beside it, then under it with the same left edge.
        assert_eq!(at(snap(r(562.0, 405.0), &other, &MAIN)), (558.0, 400.0));
        assert_eq!(at(snap(r(395.0, 552.0), &other, &MAIN)), (400.0, 558.0));
        // Too far below to follow its edge.
        assert_eq!(at(snap(r(395.0, 800.0), &other, &MAIN)), (395.0, 800.0));
    }

    #[test]
    fn a_new_widget_takes_a_free_place() {
        let first = free_spot(150.0, 150.0, &[], &MAIN);
        assert_eq!(at(first), (1762.0, 8.0));
        let mut all = vec![first];
        for _ in 0..30 {
            let next = free_spot(150.0, 150.0, &all, &MAIN);
            assert!(!all.iter().any(|o| overlap(o, &next)), "{next:?}");
            all.push(next);
        }
        // Following the edge of one would put it over the other.
        let two = [
            rect(1776.0, 216.0, 136.0, 112.0),
            rect(1344.0, 324.0, 280.0, 100.0),
        ];
        let next = free_spot(280.0, 112.0, &two, &MAIN);
        assert!(!two.iter().any(|o| overlap(o, &next)));
        let two = [rect(1500.0, 0.0, 420.0, 215.0), two[0], two[1]];
        let next = free_spot(280.0, 112.0, &two, &MAIN);
        assert!(!two.iter().any(|o| overlap(o, &next)), "{next:?}");
        // No room left at all.
        assert_eq!(
            at(free_spot(150.0, 150.0, &[MAIN.work], &MAIN)),
            (1762.0, 8.0)
        );
    }

    #[test]
    fn a_lost_screen_brings_widgets_back() {
        let saved = rect(-2000.0, 1200.0, 150.0, 150.0);
        assert_eq!(shown_at(saved, &[], &[MAIN, LEFT]), saved);
        let back = shown_at(saved, &[], &[MAIN]);
        assert_eq!(at(back), (0.0, 890.0));
        let next = shown_at(rect(-1800.0, 1200.0, 150.0, 150.0), &[back], &[MAIN]);
        assert!(!overlap(&back, &next) && next.x >= 0.0);
        assert_eq!(shown_at(saved, &[], &[]), saved);
    }

    #[test]
    fn hidden_by_several_windows_together() {
        let r = rect(100.0, 100.0, 100.0, 100.0);
        assert!(!hidden(r, &[]));
        assert!(hidden(r, &[rect(0.0, 0.0, 500.0, 500.0)]));
        let half = rect(0.0, 0.0, 150.0, 500.0);
        assert!(!hidden(r, &[half]));
        assert!(!hidden(r, &[half, rect(151.0, 0.0, 500.0, 500.0)]));
        assert!(hidden(r, &[half, rect(150.0, 0.0, 500.0, 500.0)]));
        // A hole in the middle.
        assert!(!hidden(r, &[half, rect(140.0, 0.0, 500.0, 180.0)]));
    }
}
