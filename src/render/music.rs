//! Paints the shapes of `music.rs`: progress bar and visualiser.

use super::*;
use crate::look::contrast;
use crate::music::{self, Part, Shape};

impl Renderer {
    /// Colour of the bar and of the visualiser: of the cover if asked, else as any other mark.
    pub(super) fn music_color(&self, scene: &Scene) -> Rgb {
        let look = &scene.look;
        let cover = self.cover_color.filter(|_| scene.music.cover_color);
        let mut color = cover.map_or(look.accent.unwrap_or(look.ink), |c| look.visible(c));
        // Behind the open card, a cover can be as light as this and still carry white text.
        const BEHIND: Rgb = [0.37; 3];
        let on_cover = self.backdrop.is_some() && scene.progress > 0.0 && look.tint() > 0.5;
        while on_cover && contrast(color, BEHIND) < 3.0 {
            color = color.map(|v| v + (1.0 - v) * 0.1);
        }
        color
    }

    fn parts(&self, scene: &Scene, parts: Vec<Part>, alpha: f32) {
        let lit_color = self.music_color(scene);
        for (shape, lit) in parts {
            match lit {
                Some(lit) => unsafe { self.brush.SetColor(&d2d_color(lit_color, alpha * lit)) },
                None => self.paint(&scene.look, 0.25 * alpha),
            }
            match shape {
                Shape::Pill(r) => self.fill_pill(r),
                Shape::Line(points, width) => {
                    let _ = self.curve(&points, width);
                }
            }
        }
    }

    fn curve(&self, points: &[(f32, f32)], width: f32) -> Result<()> {
        let points: Vec<_> = points.iter().map(|&(x, y)| Vector2 { x, y }).collect();
        let Some((first, rest)) = points.split_first() else {
            return Ok(());
        };
        unsafe {
            let g = self.factory.CreatePathGeometry()?;
            let sink = g.Open()?;
            sink.BeginFigure(*first, D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddLines(rest);
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            sink.Close()?;
            self.d2d.DrawGeometry(&g, &self.brush, width, None);
        }
        Ok(())
    }

    pub(super) fn progress(&self, scene: &Scene, done: f32, playing: bool) {
        self.parts(scene, music::bar(scene.music.bar, done, playing), 1.0);
    }

    pub(super) fn visual(&self, scene: &Scene, area: Rect, alpha: f32) {
        if let Some(levels) = &scene.levels {
            self.parts(
                scene,
                music::visual(scene.music.visual, levels, area),
                alpha,
            );
        }
    }
}
