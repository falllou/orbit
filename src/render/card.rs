//! The open card: the icons of its top, then the content of a tab, in the coordinates of `logic`.

use super::*;
use crate::logic::{BAR, BUTTON_Y, BUTTONS, CARD_W, SIDE};
use crate::look::{CARD, OVER};
use crate::panel::{Align, Color, Text};

/// The words of the card. Those of the tabs are in `Scene::tabs`.
pub struct Labels {
    pub settings: &'static str,
    pub chips: [&'static str; logic::CHIPS.len()],
    pub clear: &'static str,
    pub clear_all: &'static str,
    pub notices: &'static str,
    pub to_phone: &'static str,
    pub quick: [&'static str; logic::QUICK],
    pub stop: &'static str,
    pub add: &'static str,
}

/// What a tab shows without any content.
#[derive(Clone, Copy, Default)]
pub struct Note {
    pub title: &'static str,
    pub hint: &'static str,
    /// The hint is a button.
    pub ask: bool,
}

/// The content of the open card.
pub struct Card<'a> {
    pub grid: Grid,
    /// Those in sight.
    pub rows: Vec<Row>,
    pub message: Option<Message>,
    pub note: Note,
    pub hover: Option<Hit>,
    pub labels: &'a Labels,
    /// All that the list holds, and whether there is more before and after.
    pub count: usize,
    pub more: [bool; 2],
    pub chip: usize,
    /// Loudness, 0 to 1, and whether it is off.
    pub volume: Option<(f32, bool)>,
    /// Icon of the app that plays.
    pub app: Picture,
    /// Files can go to the phone.
    pub phone: bool,
    /// Time of the film that runs.
    pub film: Option<String>,
    pub slots: Vec<Option<(String, Picture)>>,
    /// The buttons under them.
    pub tools: Vec<Row>,
    /// Which part of the list is in sight, when it goes down page by page.
    pub pages: Option<String>,
    /// Upright bars: an icon, and how full.
    pub gauges: Vec<(&'static str, f32)>,
    /// Modes of power, and the one in use.
    pub power: Option<[(&'static str, bool); logic::POWER]>,
    /// The tab of the music leads to a call.
    pub calling: bool,
    /// Draws the tabs of `Tab::is_pane` and the calls, from the corner of the card.
    /// The pointer is in `hover`, as `Hit::Pane`.
    pub pane: Option<&'a dyn Fn(&Canvas)>,
}

fn glyph(tab: Tab) -> &'static str {
    match tab {
        Tab::Music => icons::MUSIC,
        Tab::Lyrics => icons::MIC_VOCAL,
        Tab::Sites => icons::GLOBE,
        Tab::Notices => icons::BELL,
        Tab::Agents => icons::TERMINAL,
        Tab::Shelf => icons::FOLDER,
        Tab::Clipboard => icons::CLIPBOARD,
        Tab::Board => icons::HOUSE,
        Tab::Day => icons::CALENDAR_DAYS,
        Tab::Controls => icons::SLIDERS_HORIZONTAL,
        Tab::Tools => icons::GRIP,
        Tab::Phone => icons::SMARTPHONE,
        Tab::Calls => icons::HEADPHONES,
    }
}

const AMBER: Rgb = [1.0, 0.62, 0.04];
const GREEN: Rgb = [0.19, 0.82, 0.35];
const RED: Rgb = [1.0, 0.27, 0.23];

/// The colours of a card on a theme.
struct Inks {
    look: Look,
    text: Color,
    dim: Color,
    card: Color,
    over: Color,
    line: Color,
    /// A surface that stands out, and what is written on it.
    full: Color,
    on: Color,
}

impl Inks {
    fn new(look: &Look) -> Inks {
        let ink = |a| d2d_color(look.ink, a);
        let full = look.accent.unwrap_or(look.ink);
        Inks {
            look: *look,
            text: ink(1.0),
            dim: ink(look.text(0.64)),
            card: ink(look.wash * CARD),
            over: ink(look.wash * OVER),
            line: ink(0.1),
            full: d2d_color(full, 1.0),
            on: d2d_color(Look::on(full), 1.0),
        }
    }

    /// A colour of ours, that shows on this theme.
    fn hue(&self, c: Rgb, a: f32) -> Color {
        d2d_color(self.look.visible(c), a)
    }

    fn surface(&self, hover: bool) -> Color {
        if hover { self.over } else { self.card }
    }
}

fn style(size: f32, color: Color) -> Text {
    Text {
        size,
        color,
        ..Default::default()
    }
}

fn bold(size: f32, color: Color) -> Text {
    Text {
        bold: true,
        ..style(size, color)
    }
}

fn center(text: Text) -> Text {
    Text {
        align: Align::Center,
        ..text
    }
}

fn mono(size: f32, color: Color) -> Text {
    Text {
        font: Font::Mono,
        ..style(size, color)
    }
}

fn icon(c: &Canvas, name: &str, r: Rect, size: f32, color: Color) {
    let text = Text {
        font: Font::Icon,
        ..center(style(size, color))
    };
    c.text(name, r, &text);
}

/// The square an icon has at the left of a card, in the middle of its height.
fn tile(r: Rect, side: f32) -> Rect {
    let x = r.x + 10.0;
    let y = r.y + (r.h - side) / 2.0;
    let (w, h) = (side, side);
    Rect { x, y, w, h }
}

/// What is left at the right of `r` after `w`.
fn after(r: Rect, w: f32) -> Rect {
    Rect {
        x: r.x + w,
        w: r.w - w,
        ..r
    }
}

/// Until `PopAxisAlignedClip`, nothing is drawn out of `r`.
fn clip(c: &Canvas, r: Rect) {
    let r = d2d_rect(r);
    unsafe {
        c.target
            .PushAxisAlignedClip(&r, D2D1_ANTIALIAS_MODE_ALIASED)
    };
}

fn line(r: Rect, y: f32, h: f32) -> Rect {
    Rect { y: r.y + y, h, ..r }
}

impl Renderer {
    pub(super) fn card(&self, scene: &Scene) {
        let open = (scene.progress * 1.8 - 0.8).clamp(0.0, 1.0);
        if open <= 0.0 {
            return;
        }
        // Laid out for the open size, and uncovered by the island.
        let corner = Matrix3x2::translation(scene.card_x, scene.rect.y);
        let c = Canvas {
            target: &self.d2d,
            brush: &self.brush,
            write: &self.write,
            w: CARD_W,
            h: scene.rect.h,
            look: None,
        };
        unsafe {
            self.d2d.SetTransform(&corner);
            if open < 1.0 {
                let layer = D2D1_LAYER_PARAMETERS1 {
                    contentBounds: D2D_RECT_F {
                        left: 0.0,
                        top: 0.0,
                        right: CARD_W,
                        bottom: VIEW_H,
                    },
                    maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                    maskTransform: Matrix3x2::identity(),
                    opacity: open,
                    ..Default::default()
                };
                self.d2d.PushLayer(&layer, None);
            }
        }
        let inks = &Inks::new(&scene.look);
        match scene.tab {
            // First: a call takes the place of any tab.
            _ if let Some(draw) = scene.card.pane => {
                let look = Some(scene.look);
                draw(&Canvas { look, ..c });
            }
            tab if tab.is_pane() => {}
            Tab::Music => self.music_card(&c, scene, inks),
            tab => {
                match tab {
                    Tab::Clipboard => self.copies_head(&c, &scene.card, inks),
                    Tab::Shelf => self.shelf_head(&c, scene, inks),
                    Tab::Tools => self.tools_head(&c, &scene.card, inks),
                    Tab::Controls => self.gauges(&c, &scene.card, inks),
                    Tab::Agents => self.agents_head(&c, &scene.card, inks),
                    _ => {}
                }
                self.list(&c, scene, inks);
            }
        }
        self.tabs(&c, scene, inks);
        unsafe {
            if open < 1.0 {
                self.d2d.PopLayer();
            }
            self.d2d.SetTransform(&Matrix3x2::identity());
        }
    }

    /// Last: the name of the icon under the pointer goes over the content.
    fn tabs(&self, c: &Canvas, scene: &Scene, inks: &Inks) {
        let n = scene.tabs.len();
        let hover = scene.card.hover;
        let gear = logic::settings_rect(n);
        let x = gear.x - 7.0;
        c.line((x, 11.0), (x, 23.0), 1.0, inks.line);
        let faint = d2d_color(scene.look.ink, scene.look.text(0.5));
        let each = scene.tabs.iter().enumerate().map(|(i, (tab, name))| {
            let on = *tab == scene.tab;
            let sign = match tab {
                Tab::Music if scene.card.calling => icons::PHONE,
                tab => glyph(*tab),
            };
            (sign, *name, logic::tab_rect(i, n), Hit::Tab(i), on)
        });
        let last = (
            icons::SETTINGS,
            scene.card.labels.settings,
            gear,
            Hit::Settings,
            false,
        );
        let mut named = None;
        for (name, label, r, hit, on) in each.chain([last]) {
            let over = hover == Some(hit);
            icon(c, name, r, 17.0, if on || over { inks.text } else { faint });
            if on {
                c.circle((r.x + r.w / 2.0, r.y + r.h - 1.0), 1.75, inks.text);
            } else if over {
                named = Some((label, r));
            }
        }
        if let Some((label, r)) = named {
            let text = center(bold(11.5, inks.on));
            let w = c.measure(label, CARD_W, &text).0 + 18.0;
            let place = Rect {
                x: r.x + (r.w - w) / 2.0,
                y: r.y + r.h + 2.0,
                w,
                h: 21.0,
            };
            c.fill(place, 10.5, inks.full);
            c.text(label, place, &text);
        }
    }

    fn music_card(&self, c: &Canvas, scene: &Scene, inks: &Inks) {
        let card = &scene.card;
        let faint = |on: bool| if on { inks.text } else { inks.dim };
        let round = card.hover == Some(Hit::Style);
        c.fill(logic::STYLE, 10.0, inks.surface(round));
        icon(c, icons::PALETTE, logic::STYLE, 17.0, inks.text);
        self.sound(c, card, inks);
        let Some(t) = scene.track else {
            return self.note(c, scene, inks, 120.0);
        };
        let cover = logic::COVER;
        self.picture(&scene.look, cover, 16.0, 1.0);
        if self.cover.is_none() {
            icon(c, icons::MUSIC, cover, 34.0, inks.dim);
        }
        // The app that plays, in a hole of the cover.
        let badge = Rect {
            x: cover.x + cover.w - 22.0,
            y: cover.y + cover.h - 24.0,
            w: 30.0,
            h: 30.0,
        };
        let ground = scene.look.bottom.map(|v| v * 0.9);
        c.fill(badge, 11.0, d2d_color(ground, 1.0));
        let badge = Rect {
            x: badge.x + 3.0,
            y: badge.y + 3.0,
            w: 24.0,
            h: 24.0,
        };
        match card.app.as_ref().and_then(|p| self.pictures.get(&p.0)) {
            Some(b) => c.picture(b, badge, 1.0),
            None => {
                let mark = self.music_color(scene);
                c.fill(badge, 8.0, d2d_color(mark, 1.0));
                icon(c, icons::MUSIC, badge, 14.0, d2d_color(Look::on(mark), 1.0));
            }
        }
        let area = Rect {
            x: cover.x + cover.w + 20.0,
            y: 62.0,
            w: 172.0,
            h: 27.0,
        };
        c.text(&t.title, area, &bold(20.0, inks.text));
        c.text(&t.artist, line(area, 27.0, 20.0), &style(15.0, inks.dim));
        for (x, action) in BUTTONS {
            if card.hover == Some(Hit::Media(action)) {
                c.circle((x, BUTTON_Y), logic::BUTTON_R, inks.over);
            }
            self.media(c, action, t.playing, (x, BUTTON_Y), inks.text);
        }
        let known = t.duration > 0.0;
        let place = t.position();
        if known {
            self.progress(scene, (place / t.duration) as f32, t.playing);
        }
        let area = Rect {
            y: 175.0,
            h: 20.0,
            ..BAR
        };
        let time = |bright| Text {
            bold: true,
            ..mono(13.0, faint(bright))
        };
        c.text(&logic::clock(place), area, &time(true));
        if known {
            // The minus sign is as wide as a digit.
            let left = format!("\u{2212}{}", logic::clock(t.duration - place));
            let text = Text {
                align: Align::Right,
                ..time(true)
            };
            c.text(&left, area, &text);
        }
        // Between the loudness and the time left.
        let seen = Rect {
            x: 336.0,
            y: 174.0,
            w: 70.0,
            h: 22.0,
        };
        self.visual(scene, seen, 1.0);
    }

    fn sound(&self, c: &Canvas, card: &Card, inks: &Inks) {
        let Some((level, muted)) = card.volume else {
            return;
        };
        let name = match level {
            _ if muted => icons::VOLUME_X,
            ..0.5 => icons::VOLUME_1,
            _ => icons::VOLUME_2,
        };
        let color = if card.hover == Some(Hit::Mute) {
            inks.text
        } else {
            inks.dim
        };
        icon(c, name, logic::MUTE, 18.0, color);
        let over = matches!(card.hover, Some(Hit::Volume(_)));
        let level = if muted { 0.0 } else { level };
        self.level(c, logic::VOLUME, level, inks);
        if over {
            let x = logic::VOLUME.x + logic::VOLUME.w * level;
            c.circle((x, logic::VOLUME.y + 2.0), 6.0, inks.full);
        }
    }

    fn level(&self, c: &Canvas, r: Rect, level: f32, inks: &Inks) {
        c.fill(r, r.h, d2d_color(inks.look.ink, 0.2));
        if level > 0.0 {
            let w = (r.w * level.min(1.0)).max(r.h);
            c.fill(Rect { w, ..r }, r.h, inks.full);
        }
    }

    /// The solid signs of a player, which the font only has as outlines.
    fn media(&self, c: &Canvas, action: Action, playing: bool, at: (f32, f32), color: Color) {
        let bar = |x: f32| {
            let r = Rect {
                x: at.0 + x,
                y: at.1 - 13.0,
                w: 8.0,
                h: 26.0,
            };
            c.fill(r, 1.5, color);
        };
        // From its base at x to its tip at x + w; a negative w points to the left.
        let triangle = |x: f32, w: f32, h: f32| -> Result<()> {
            let p = |dx: f32, dy: f32| Vector2 {
                x: at.0 + dx,
                y: at.1 + dy,
            };
            unsafe {
                let g = self.factory.CreatePathGeometry()?;
                let sink = g.Open()?;
                sink.BeginFigure(p(x, -h / 2.0), D2D1_FIGURE_BEGIN_FILLED);
                sink.AddLines(&[p(x + w, 0.0), p(x, h / 2.0)]);
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                sink.Close()?;
                let brush = c.paint(color);
                c.target.FillGeometry(&g, brush, None);
                // Softens the corners.
                c.target.DrawGeometry(&g, brush, 1.5, None);
            }
            Ok(())
        };
        let _ = match action {
            Action::PlayPause if playing => {
                bar(-11.0);
                bar(3.0);
                Ok(())
            }
            Action::PlayPause => triangle(-8.0, 20.0, 24.0),
            Action::Next => triangle(-10.0, 9.0, 14.0).and(triangle(0.5, 9.0, 14.0)),
            Action::Previous => triangle(10.0, -9.0, 14.0).and(triangle(-0.5, -9.0, 14.0)),
            Action::Seek(_) => Ok(()),
        };
    }

    /// Nothing to show: an icon, a sentence, and what to do about it.
    fn note(&self, c: &Canvas, scene: &Scene, inks: &Inks, middle: f32) {
        let note = &scene.card.note;
        let all = Rect {
            x: SIDE,
            y: 0.0,
            w: CARD_W - 2.0 * SIDE,
            h: 24.0,
        };
        let mark = Rect {
            x: CARD_W / 2.0 - 20.0,
            y: middle - 50.0,
            w: 40.0,
            h: 40.0,
        };
        c.fill(mark, 13.0, inks.card);
        icon(c, glyph(scene.tab), mark, 19.0, inks.dim);
        c.text(
            note.title,
            line(all, middle, 22.0),
            &center(bold(15.0, inks.text)),
        );
        if note.ask {
            let text = center(bold(13.0, inks.on));
            let w = c.measure(note.hint, CARD_W, &text).0 + 32.0;
            let button = Rect {
                x: (CARD_W - w) / 2.0,
                y: middle + 32.0,
                w,
                h: 32.0,
            };
            c.fill(button, 16.0, inks.full);
            c.text(note.hint, button, &text);
        } else {
            c.text(
                note.hint,
                line(all, middle + 22.0, 20.0),
                &center(style(12.5, inks.dim)),
            );
        }
    }

    /// The same on one line, where a list would start.
    fn short_note(&self, c: &Canvas, scene: &Scene, inks: &Inks) {
        let note = &scene.card.note;
        let r = logic::note_rect(scene.tab);
        c.fill(r, 16.0, inks.card);
        let mark = tile(r, 36.0);
        c.fill(mark, 12.0, inks.card);
        icon(c, glyph(scene.tab), mark, 18.0, inks.dim);
        let text = after(r, 58.0);
        if note.ask {
            // Above its button, there would be no room for both at their side.
            let label = center(bold(13.0, inks.on));
            let w = c.measure(note.hint, r.w, &label).0 + 28.0;
            let button = Rect {
                x: r.x + r.w - w - 12.0,
                y: r.y + 14.0,
                w,
                h: 32.0,
            };
            c.fill(button, 16.0, inks.full);
            c.text(note.hint, button, &label);
            let w = button.x - text.x - 8.0;
            c.text(note.title, Rect { w, ..text }, &bold(14.0, inks.text));
            return;
        }
        let w = text.w - 12.0;
        let text = Rect { w, ..text };
        c.text(note.title, line(text, 11.0, 20.0), &bold(14.0, inks.text));
        c.text(note.hint, line(text, 31.0, 18.0), &style(12.5, inks.dim));
    }

    fn choice(&self, c: &Canvas, text: &str, r: Rect, on: bool, over: bool, inks: &Inks) {
        let (ground, ink) = match (on, over) {
            (true, _) => (inks.full, inks.on),
            (_, true) => (inks.over, inks.text),
            _ => (inks.card, inks.dim),
        };
        c.fill(r, r.h / 2.0, ground);
        c.text(text, r, &center(bold(12.5, ink)));
    }

    /// A word that is a button.
    fn word(&self, c: &Canvas, text: &str, r: Rect, over: bool, inks: &Inks) {
        if over {
            c.fill(r, r.h / 2.0, inks.over);
        }
        let ink = if over { inks.text } else { inks.dim };
        c.text(text, r, &center(bold(12.5, ink)));
    }

    fn copies_head(&self, c: &Canvas, card: &Card, inks: &Inks) {
        for (i, name) in card.labels.chips.iter().enumerate() {
            let over = card.hover == Some(Hit::Chip(i));
            self.choice(c, name, logic::chip_rect(i), card.chip == i, over, inks);
        }
        // It would also empty what is not shown.
        if card.chip == 0
            && card.count > 0
            && let Some(r) = logic::clear_rect(Tab::Clipboard, &card.grid)
        {
            let over = card.hover == Some(Hit::Clear);
            self.word(c, card.labels.clear, r, over, inks);
        }
        let over = card.hover == Some(Hit::Layout);
        let name = if card.grid.lines > 1 {
            icons::GRID_2X2
        } else {
            icons::LAYOUT_GRID
        };
        let ink = if over { inks.text } else { inks.dim };
        icon(c, name, logic::LAYOUT, 17.0, ink);
    }

    fn shelf_head(&self, c: &Canvas, scene: &Scene, inks: &Inks) {
        let card = &scene.card;
        if card.count == 0 {
            return self.empty_shelf(c, card, inks);
        }
        let name = scene.tabs.iter().find(|t| t.0 == Tab::Shelf);
        let head = Rect {
            x: SIDE + 4.0,
            y: 35.0,
            w: 200.0,
            h: 30.0,
        };
        c.text(name.map_or("", |t| t.1), head, &bold(16.0, inks.text));
        if card.phone {
            let r = logic::PHONE;
            let over = card.hover == Some(Hit::Phone);
            c.fill(
                r,
                r.h / 2.0,
                Color {
                    a: if over { 0.85 } else { 1.0 },
                    ..inks.full
                },
            );
            let mark = Rect { w: 40.0, ..r };
            icon(c, icons::SMARTPHONE, mark, 16.0, inks.on);
            c.text(card.labels.to_phone, after(r, 36.0), &bold(13.0, inks.on));
        }
    }

    fn empty_shelf(&self, c: &Canvas, card: &Card, inks: &Inks) {
        let zone = logic::EMPTY_SHELF;
        self.dashed(c, zone, 20.0, inks);
        // A picture, a page and a folder, fanned out.
        let faint = d2d_color(inks.look.ink, 0.3);
        for (i, (name, x, y)) in [
            (icons::IMAGE, 50.0, 18.0),
            (icons::FILE_TEXT, 92.0, 12.0),
            (icons::FOLDER, 134.0, 18.0),
        ]
        .into_iter()
        .enumerate()
        {
            let r = Rect {
                x,
                y: zone.y + y,
                w: 46.0,
                h: 46.0,
            };
            icon(c, name, r, if i == 1 { 42.0 } else { 36.0 }, faint);
        }
        let text = Rect {
            x: 208.0,
            w: zone.w - 200.0,
            ..zone
        };
        c.text(
            card.note.title,
            line(text, 16.0, 22.0),
            &bold(15.0, inks.text),
        );
        c.text(
            card.note.hint,
            line(text, 39.0, 20.0),
            &style(12.5, inks.dim),
        );
    }

    fn dashed(&self, c: &Canvas, r: Rect, radius: f32, inks: &Inks) {
        let shape = D2D1_ROUNDED_RECT {
            rect: d2d_rect(r),
            radiusX: radius,
            radiusY: radius,
        };
        let brush = c.paint(d2d_color(inks.look.ink, 0.28));
        let width = 1.5;
        unsafe {
            c.target
                .DrawRoundedRectangle(&shape, brush, width, &self.dashes)
        };
    }

    fn tools_head(&self, c: &Canvas, card: &Card, inks: &Inks) {
        let marks = [icons::CAMERA, icons::SCISSORS, ""];
        for (i, mark) in marks.into_iter().enumerate() {
            let r = logic::quick_rect(i);
            c.fill(r, 18.0, inks.surface(card.hover == Some(Hit::Quick(i))));
            let film = card.film.as_ref().filter(|_| mark.is_empty());
            let text = film.map_or(card.labels.quick[i].to_string(), |time| {
                format!("{} {time}", card.labels.stop)
            });
            let look = bold(14.0, inks.text);
            let w = c.measure(&text, r.w, &look).0;
            let x = r.x + (r.w - w - 26.0) / 2.0;
            let place = Rect { x, w: 18.0, ..r };
            let red = d2d_color(RED, 1.0);
            match (mark, film) {
                ("", Some(_)) => {
                    let stop = Rect {
                        x: x + 3.0,
                        y: r.y + r.h / 2.0 - 6.0,
                        w: 12.0,
                        h: 12.0,
                    };
                    c.fill(stop, 3.0, red);
                }
                ("", None) => c.circle((x + 9.0, r.y + r.h / 2.0), 6.5, red),
                _ => icon(c, mark, place, 18.0, inks.text),
            }
            c.text(
                &text,
                Rect {
                    x: x + 26.0,
                    w: w + 2.0,
                    ..r
                },
                &look,
            );
        }
        for (i, slot) in card.slots.iter().enumerate() {
            let r = logic::slot_rect(i);
            let over = card.hover == Some(Hit::Slot(i));
            let place = Rect {
                x: r.x + (r.w - logic::SLOT) / 2.0,
                y: r.y,
                w: logic::SLOT,
                h: logic::SLOT,
            };
            let ink = if over { inks.text } else { inks.dim };
            let name = match slot {
                None => {
                    if over {
                        c.fill(place, 16.0, inks.card);
                    }
                    self.dashed(c, place, 16.0, inks);
                    icon(c, icons::PLUS, place, 19.0, ink);
                    card.labels.add
                }
                Some((name, picture)) => {
                    c.fill(place, 16.0, inks.surface(over));
                    let mark = Rect {
                        x: place.x + 11.0,
                        y: place.y + 11.0,
                        w: 32.0,
                        h: 32.0,
                    };
                    match picture.as_ref().and_then(|p| self.pictures.get(&p.0)) {
                        Some(b) => c.picture(b, mark, 1.0),
                        None => icon(c, icons::ROCKET, mark, 20.0, inks.dim),
                    }
                    name
                }
            };
            let under = Rect {
                y: place.y + place.h + 4.0,
                h: 17.0,
                ..r
            };
            c.text(name, under, &center(style(11.5, ink)));
        }
        for (i, tool) in card.tools.iter().enumerate() {
            let r = logic::tool_rect(i, card.tools.len());
            // Unfolded, its list is below.
            let (ground, ink) = if tool.marked {
                (inks.full, inks.on)
            } else {
                let over = card.hover == Some(Hit::Tool(i));
                (inks.surface(over), inks.text)
            };
            c.fill(r, 16.0, ground);
            let look = bold(13.0, ink);
            let w = c.measure(&tool.text, r.w, &look).0;
            let x = r.x + (r.w - w - 24.0) / 2.0;
            icon(c, tool.icon, Rect { x, w: 18.0, ..r }, 16.0, ink);
            let (x, w) = (x + 24.0, w + 2.0);
            c.text(&tool.text, Rect { x, w, ..r }, &look);
        }
    }

    fn gauges(&self, c: &Canvas, card: &Card, inks: &Inks) {
        for (i, (mark, level)) in card.gauges.iter().enumerate() {
            let r = logic::gauge_rect(i);
            let full = Rect {
                h: r.h * level,
                y: r.y + r.h * (1.0 - level),
                ..r
            };
            // Its content twice, each time in the colour that shows on its half.
            for (part, ground, ink) in [
                (
                    Rect {
                        h: r.h - full.h,
                        ..r
                    },
                    inks.card,
                    inks.text,
                ),
                (full, inks.full, inks.on),
            ] {
                clip(c, part);
                c.fill(r, 20.0, ground);
                let text = format!("{:.0}%", level * 100.0);
                c.text(&text, line(r, 10.0, 18.0), &center(bold(13.0, ink)));
                icon(c, mark, line(r, r.h - 36.0, 22.0), 20.0, ink);
                unsafe { c.target.PopAxisAlignedClip() };
            }
        }
        if let Some(modes) = &card.power {
            let first = logic::power_rect(0);
            let all = Rect {
                x: first.x - 4.0,
                y: first.y - 4.0,
                w: first.w * modes.len() as f32 + 8.0,
                h: first.h + 8.0,
            };
            c.fill(all, all.h / 2.0, inks.card);
            for (i, (name, on)) in modes.iter().enumerate() {
                let r = logic::power_rect(i);
                let over = card.hover == Some(Hit::Power(i));
                if *on {
                    c.fill(r, r.h / 2.0, inks.full);
                }
                let ink = match (on, over) {
                    (true, _) => inks.on,
                    (_, true) => inks.text,
                    _ => inks.dim,
                };
                c.text(name, r, &center(bold(13.0, ink)));
            }
        }
    }

    /// While no agent spoke: what could, then the buttons of the list.
    fn agents_head(&self, c: &Canvas, card: &Card, inks: &Inks) {
        if card.note.title.is_empty() {
            return;
        }
        let marks = [
            (icons::SPARKLES, [0.95, 0.5, 0.36]),
            (icons::TERMINAL, [0.2, 0.78, 0.55]),
            (icons::BOT, [0.36, 0.6, 1.0]),
            (icons::ZAP, [0.76, 0.42, 0.96]),
        ];
        for (i, (mark, hue)) in marks.into_iter().enumerate() {
            let r = Rect {
                x: CARD_W / 2.0 - 85.0 + i as f32 * 45.0,
                y: 60.0,
                w: 35.0,
                h: 35.0,
            };
            c.fill(r, 12.0, inks.hue(hue, 0.18));
            icon(c, mark, r, 17.0, inks.hue(hue, 1.0));
        }
        let all = Rect {
            x: SIDE,
            y: 0.0,
            w: CARD_W - 2.0 * SIDE,
            h: 0.0,
        };
        c.text(
            card.note.title,
            line(all, 108.0, 22.0),
            &center(bold(16.0, inks.text)),
        );
        c.text(
            card.note.hint,
            line(all, 131.0, 20.0),
            &center(style(12.5, inks.dim)),
        );
    }

    fn list(&self, c: &Canvas, scene: &Scene, inks: &Inks) {
        let card = &scene.card;
        for (i, row) in card.rows.iter().enumerate() {
            let r = card.grid.cell(i);
            let over = card.hover == Some(Hit::Row(i));
            match scene.tab {
                Tab::Lyrics => {
                    let color = if row.bright || over {
                        inks.text
                    } else {
                        inks.dim
                    };
                    let text = if row.bright {
                        bold(17.0, color)
                    } else {
                        style(15.0, color)
                    };
                    c.text(&row.text, after(r, 6.0), &text);
                }
                Tab::Clipboard => {
                    // The last one runs out of the card: it stops before the round corner.
                    let room = Rect {
                        x: 0.0,
                        w: CARD_W - 8.0,
                        y: r.y - 4.0,
                        h: r.h + 8.0,
                    };
                    clip(c, room);
                    self.copy(c, row, r, over, inks);
                    unsafe { c.target.PopAxisAlignedClip() };
                }
                Tab::Shelf => self.file(c, row, r, over, inks),
                Tab::Controls if card.grid.columns > 1 => {
                    let unfold = card.hover == Some(Hit::Unfold(i));
                    self.tile(c, row, r, over, unfold, inks);
                }
                _ => self.row(c, row, r, over, inks),
            }
        }
        if let Some(m) = &card.message {
            let over = matches!(card.hover, Some(Hit::Row(1..)));
            self.message(c, m, logic::message_rect(), over, inks);
        }
        for (next, more) in [false, true].into_iter().zip(card.more) {
            if card.grid.across && more {
                let r = card.grid.page(next);
                // Opaque: it is over the cards.
                c.fill(r, r.h / 2.0, d2d_color(inks.look.bottom, 1.0));
                c.fill(
                    r,
                    r.h / 2.0,
                    inks.surface(card.hover == Some(Hit::Page(next))),
                );
                c.outline(r, r.h / 2.0, 1.0, d2d_color(inks.look.ink, 0.25));
                let name = if next {
                    icons::CHEVRON_RIGHT
                } else {
                    icons::CHEVRON_LEFT
                };
                icon(c, name, r, 17.0, inks.text);
            }
        }
        match scene.tab {
            _ if !card.rows.is_empty() => {}
            Tab::Shelf | Tab::Agents | Tab::Tools => {}
            Tab::Clipboard | Tab::Notices => self.short_note(c, scene, inks),
            tab => self.note(c, scene, inks, tab.height() / 2.0 + 18.0),
        }
        if scene.tab == Tab::Notices
            && card.count > 0
            && let Some(clear) = logic::clear_rect(Tab::Notices, &card.grid)
        {
            let name = card.labels.notices;
            let one = name.strip_suffix('s').filter(|_| card.count == 1);
            let text = format!("{} {}", card.count, one.unwrap_or(name));
            let left = Rect {
                x: SIDE,
                w: clear.x - SIDE - 6.0,
                ..clear
            };
            let right = Text {
                align: Align::Right,
                ..bold(12.5, inks.dim)
            };
            c.text(&text, left, &right);
            let over = card.hover == Some(Hit::Clear);
            let word = Rect { ..clear };
            if over {
                c.fill(word, word.h / 2.0, inks.over);
            }
            c.text(card.labels.clear_all, word, &center(bold(12.5, inks.text)));
            if let Some(pages) = &card.pages {
                self.pages(c, card, pages, inks);
            }
        }
    }

    /// The two buttons that turn the pages of a list, and where it is.
    fn pages(&self, c: &Canvas, card: &Card, pages: &str, inks: &Inks) {
        let sides = [(false, icons::CHEVRON_LEFT), (true, icons::CHEVRON_RIGHT)];
        for (next, name) in sides {
            let r = card.grid.page(next);
            let more = card.more[usize::from(next)];
            if more {
                let over = card.hover == Some(Hit::Page(next));
                c.fill(r, r.h / 2.0, inks.surface(over));
            }
            let ink = if more { inks.text } else { inks.line };
            icon(c, name, r, 15.0, ink);
        }
        let (before, after) = (card.grid.page(false), card.grid.page(true));
        let x = before.x + before.w;
        let w = after.x - x;
        let text = center(mono(11.5, inks.dim));
        c.text(pages, Rect { x, w, ..before }, &text);
    }

    /// A line with an icon, one or two texts, and what goes at its end.
    fn row(&self, c: &Canvas, row: &Row, r: Rect, over: bool, inks: &Inks) {
        let radius = 16.0;
        let ink = if row.bright || over {
            inks.text
        } else {
            inks.dim
        };
        match row.kind {
            Kind::Note => {
                let text = Text {
                    bold: true,
                    ..mono(11.5, inks.dim)
                };
                c.text(&row.text, after(r, 12.0), &text);
                return;
            }
            Kind::Nested => {
                if over {
                    c.fill(r, radius, inks.card);
                }
                c.outline(r, radius, 1.0, inks.line);
            }
            Kind::Card => c.fill(r, radius, inks.surface(over)),
        }
        let side = logic::icon_side(r);
        let mark = tile(r, side);
        let picture = row.picture.as_ref().and_then(|p| self.pictures.get(&p.0));
        if row.marked {
            c.fill(mark, side * 0.33, inks.full);
        } else {
            c.fill(mark, side * 0.33, inks.card);
        }
        match picture {
            Some(b) => {
                let k = side - 10.0;
                let place = Rect {
                    x: mark.x + 5.0,
                    y: mark.y + 5.0,
                    w: k,
                    h: k,
                };
                c.picture(b, place, 1.0);
            }
            None => {
                let ink = if row.marked { inks.on } else { ink };
                let name = if row.icon.is_empty() {
                    icons::CIRCLE
                } else {
                    row.icon
                };
                icon(c, name, mark, side * 0.52, ink);
            }
        }
        let mut area = after(r, side + 22.0);
        area.w -= 14.0;
        if !row.aside.is_empty() || !row.badge.is_empty() {
            let time = Text {
                align: Align::Right,
                ..mono(11.5, inks.dim)
            };
            let w = c.measure(&row.aside, r.w, &time).0.max(28.0);
            let end = Rect {
                x: area.x + area.w - w - 1.0,
                w: w + 1.0,
                ..area
            };
            let (top, bottom) = (line(end, 10.0, 20.0), line(end, 31.0, 18.0));
            c.text(
                &row.aside,
                if row.sub.is_empty() { end } else { top },
                &time,
            );
            let count = Text {
                bold: true,
                color: inks.text,
                ..time
            };
            c.text(&row.badge, bottom, &count);
            area.w -= w + 10.0;
        }
        let text = bold(if r.h > 50.0 { 14.5 } else { 13.5 }, ink);
        if let Some(level) = row.level {
            c.text(&row.text, line(area, 3.0, r.h - 16.0), &text);
            self.level(c, logic::level_rect(r), level.clamp(0.0, 1.0), inks);
        } else if row.sub.is_empty() {
            c.text(&row.text, area, &text);
        } else {
            let y = r.h / 2.0;
            c.text(&row.text, line(area, y - 20.0, 20.0), &text);
            c.text(&row.sub, line(area, y, 18.0), &style(12.5, inks.dim));
        }
    }

    /// A square of the controls.
    fn tile(&self, c: &Canvas, row: &Row, r: Rect, over: bool, unfold: bool, inks: &Inks) {
        let night = row.icon == icons::MOON;
        let hue = if night { Some(AMBER) } else { None };
        match hue.filter(|_| row.marked) {
            Some(hue) => c.fill(r, 18.0, inks.hue(hue, if over { 0.36 } else { 0.28 })),
            None if row.marked => c.fill(r, 18.0, inks.over),
            None => c.fill(r, 18.0, inks.surface(over)),
        }
        let mark = Rect {
            x: r.x + 9.0,
            y: r.y + 7.0,
            w: 27.0,
            h: 27.0,
        };
        let (ground, ink) = match hue {
            Some(hue) if row.marked => {
                let hue = inks.look.visible(hue);
                (d2d_color(hue, 1.0), d2d_color(Look::on(hue), 1.0))
            }
            _ if row.marked => (inks.full, inks.on),
            _ if row.icon == icons::BATTERY_CHARGING => {
                (inks.hue(GREEN, 0.25), inks.hue(GREEN, 1.0))
            }
            _ => (inks.card, inks.text),
        };
        c.fill(mark, 13.5, ground);
        icon(c, row.icon, mark, 15.0, ink);
        if row.holds {
            let place = logic::chevron_rect(r);
            let ink = if unfold { inks.text } else { inks.dim };
            icon(c, icons::CHEVRON_RIGHT, line(place, 5.0, 31.0), 17.0, ink);
        }
        let area = Rect {
            x: r.x + 11.0,
            w: r.w - 16.0,
            ..r
        };
        c.text(&row.text, line(area, 36.0, 17.0), &bold(13.0, inks.text));
        match row.level {
            Some(level) => {
                let bar = Rect {
                    h: 4.0,
                    y: r.y + 58.0,
                    w: area.w - 6.0,
                    ..area
                };
                self.level(c, bar, level, inks);
            }
            None => c.text(&row.sub, line(area, 51.0, 15.0), &style(12.0, inks.dim)),
        }
    }

    fn message(&self, c: &Canvas, m: &Message, r: Rect, hover: bool, inks: &Inks) {
        c.fill(r, 18.0, inks.surface(hover));
        let Ok((layout, lines)) = self.layout(&m.text, m.title) else {
            return;
        };
        let most = logic::MESSAGE_LINES;
        let first = m.line.min(lines.saturating_sub(most));
        let area = line(r, 4.0, most as f32 * logic::MESSAGE_LINE_H);
        let start = Vector2 {
            x: r.x + 14.0,
            y: area.y - first as f32 * logic::MESSAGE_LINE_H,
        };
        unsafe {
            clip(c, area);
            let options = D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT;
            c.target
                .DrawTextLayout(start, &layout, c.paint(inks.text), options);
            c.target.PopAxisAlignedClip();
        }
        if lines > most {
            let part = (area.h - 12.0) / lines as f32;
            let mark = Rect {
                x: r.x + r.w - 9.0,
                y: area.y + 6.0 + first as f32 * part,
                w: 3.0,
                h: most as f32 * part,
            };
            c.fill(mark, 1.5, d2d_color(inks.look.ink, 0.4));
        }
    }

    /// Fills `r` with a picture, cut to its shape.
    fn filled(&self, c: &Canvas, b: &ID2D1Bitmap1, r: Rect, radius: f32) {
        let size = unsafe { b.GetSize() };
        let k = (r.w / size.width).max(r.h / size.height);
        let place = Matrix3x2 {
            m11: k,
            m12: 0.0,
            m21: 0.0,
            m22: k,
            m31: r.x + (r.w - size.width * k) / 2.0,
            m32: r.y + (r.h - size.height * k) / 2.0,
        };
        let shape = D2D1_ROUNDED_RECT {
            rect: d2d_rect(r),
            radiusX: radius,
            radiusY: radius,
        };
        unsafe {
            if let Ok(brush) = c.target.CreateBitmapBrush(b, None, None) {
                brush.SetInterpolationMode(D2D1_BITMAP_INTERPOLATION_MODE_LINEAR);
                brush.SetTransform(&place);
                c.target.FillRoundedRectangle(&shape, &brush);
            }
        }
    }

    /// A copy: its kind and its time, what it holds, and how much.
    fn copy(&self, c: &Canvas, row: &Row, r: Rect, over: bool, inks: &Inks) {
        const HEAD: f32 = 26.0;
        const BAND: f32 = 0.13;
        let radius = 16.0;
        c.fill(r, radius, inks.surface(over));
        let hue = match row.icon {
            icons::IMAGE => GREEN,
            icons::LINK => [0.4, 0.65, 1.0],
            icons::FILES => AMBER,
            icons::PIN => [0.78, 0.5, 0.98],
            _ => inks.look.ink,
        };
        unsafe {
            clip(c, line(r, 0.0, HEAD));
            c.fill(r, radius, inks.hue(hue, BAND));
            c.target.PopAxisAlignedClip();
        }
        let head = Rect {
            x: r.x + 10.0,
            w: r.w - 20.0,
            ..line(r, 0.0, HEAD)
        };
        let hue = d2d_color(inks.look.label(hue, BAND), 1.0);
        icon(c, row.icon, Rect { w: 15.0, ..head }, 14.0, hue);
        let time = Text {
            align: Align::Right,
            ..mono(10.5, inks.dim)
        };
        let mut w = c.measure(&row.aside, r.w, &time).0;
        c.text(&row.aside, head, &time);
        if row.pinned {
            w += 17.0;
            let x = head.x + head.w - w;
            icon(c, icons::PIN, Rect { x, w: 13.0, ..head }, 12.0, inks.text);
        }
        let name = Rect {
            x: head.x + 21.0,
            w: head.w - 25.0 - w,
            ..head
        };
        c.text(&row.badge, name, &bold(11.5, hue));
        // The smaller ones have no room for the last line.
        let foot = if r.h > 100.0 { 24.0 } else { 0.0 };
        let body = line(r, HEAD, r.h - HEAD - foot);
        if let Some(b) = row.picture.as_ref().and_then(|p| self.pictures.get(&p.0)) {
            let inner = Rect {
                x: r.x + 6.0,
                y: body.y + 6.0,
                w: r.w - 12.0,
                h: body.h - if foot > 0.0 { 8.0 } else { 12.0 },
            };
            self.filled(c, b, inner, 10.0);
        } else {
            let area = Rect {
                x: r.x + 11.0,
                y: body.y + 7.0,
                w: r.w - 22.0,
                h: body.h - 9.0,
            };
            // Whole lines only.
            let area = Rect {
                h: (area.h / 16.0).floor() * 16.0,
                ..area
            };
            let text = Text {
                wrap: true,
                ..style(12.5, inks.text)
            };
            clip(c, area);
            c.text(&row.text, area, &text);
            unsafe { c.target.PopAxisAlignedClip() };
        }
        if foot > 0.0 {
            let area = Rect {
                x: r.x + 11.0,
                w: r.w - 22.0,
                ..line(r, r.h - foot - 1.0, foot)
            };
            c.text(&row.sub, area, &style(11.5, inks.dim));
        }
        if row.marked || over {
            let ink = if row.marked { inks.full } else { inks.line };
            c.outline(r, radius, 1.5, ink);
        }
    }

    fn file(&self, c: &Canvas, row: &Row, r: Rect, over: bool, inks: &Inks) {
        c.fill(r, 18.0, inks.surface(over));
        let place = Rect {
            x: r.x + 8.0,
            y: r.y + 8.0,
            w: r.w - 16.0,
            h: 54.0,
        };
        match row.picture.as_ref().and_then(|p| self.pictures.get(&p.0)) {
            Some(b) => {
                let size = unsafe { b.GetSize() };
                let square = (size.width / size.height - 1.0).abs() < 0.05;
                if square && size.width <= 64.0 {
                    // An icon keeps its size.
                    let side = 44.0;
                    let mark = Rect {
                        x: place.x + (place.w - side) / 2.0,
                        y: place.y + 5.0,
                        w: side,
                        h: side,
                    };
                    c.picture(b, mark, 1.0);
                } else {
                    self.filled(c, b, place, 11.0);
                }
            }
            None => icon(c, row.icon, place, 28.0, inks.dim),
        }
        let area = Rect {
            x: r.x + 6.0,
            w: r.w - 12.0,
            ..r
        };
        c.text(
            &row.text,
            line(area, 66.0, 18.0),
            &center(bold(12.0, inks.text)),
        );
        c.text(
            &row.sub,
            line(area, 84.0, 15.0),
            &center(mono(10.5, inks.dim)),
        );
    }
}
