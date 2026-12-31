//! Letters that look like polished metal, for the text widget. They stand on the wallpaper
//! without a card: light metal shows on a dark one, their dark edge on a light one.

/// From the top of the capitals (0) to the line they stand on (1): a sky, its horizon, the ground
/// it shines on.
const METAL: [(f32, u32); 6] = [
    (0.0, 0xffffff),
    (0.3, 0xc3cbd6),
    (0.5, 0xf6f9fc),
    (0.54, 0xa6b0be),
    (0.8, 0xc9d0da),
    (1.0, 0xffffff),
];
const EDGE: u32 = 0x060709;
/// Width of the edge around the letters, as a part of their size.
const EDGE_WIDTH: f32 = 0.035;

#[cfg(windows)]
pub use win::draw;

#[cfg(windows)]
mod win {
    use super::*;
    use crate::logic::Rect;
    use crate::panel::{Canvas, Text, color};
    use std::sync::Mutex;
    use windows::Win32::Foundation::E_NOTIMPL;
    use windows::Win32::Graphics::Direct2D::Common::*;
    use windows::Win32::Graphics::Direct2D::*;
    use windows::Win32::Graphics::DirectWrite::*;
    use windows::core::{BOOL, IUnknown, Interface, Ref, Result, implement};
    use windows_core::{ComObject, IUnknownImpl};
    use windows_numerics::{Matrix3x2, Vector2};

    /// The shape of letters that follow each other, their size, and the height of their line.
    struct Run {
        shape: ID2D1TransformedGeometry,
        size: f32,
        base: f32,
    }

    /// Takes the letters from the layout, which already chose their fonts, accents and places.
    #[implement(IDWriteTextRenderer, Agile = false)]
    struct Shapes {
        factory: ID2D1Factory,
        bottom: f32,
        runs: Mutex<Vec<Run>>,
    }

    impl IDWritePixelSnapping_Impl for Shapes_Impl {
        fn IsPixelSnappingDisabled(&self, _: *const core::ffi::c_void) -> Result<BOOL> {
            Ok(true.into())
        }

        fn GetCurrentTransform(
            &self,
            _: *const core::ffi::c_void,
            transform: *mut DWRITE_MATRIX,
        ) -> Result<()> {
            let same = DWRITE_MATRIX {
                m11: 1.0,
                m22: 1.0,
                ..Default::default()
            };
            // SAFETY: DirectWrite gives the place to fill.
            unsafe { transform.write(same) };
            Ok(())
        }

        fn GetPixelsPerDip(&self, _: *const core::ffi::c_void) -> Result<f32> {
            Ok(1.0)
        }
    }

    impl IDWriteTextRenderer_Impl for Shapes_Impl {
        fn DrawGlyphRun(
            &self,
            _: *const core::ffi::c_void,
            x: f32,
            base: f32,
            _: DWRITE_MEASURING_MODE,
            run: *const DWRITE_GLYPH_RUN,
            _: *const DWRITE_GLYPH_RUN_DESCRIPTION,
            _: Ref<IUnknown>,
        ) -> Result<()> {
            // The lines of a long text that have no room.
            if base > self.bottom {
                return Ok(());
            }
            // SAFETY: the run and its lists, of which only the offsets may be missing, live until
            // this returns.
            unsafe {
                let run = &*run;
                let Some(face) = &*run.fontFace else {
                    return Ok(());
                };
                let path = self.factory.CreatePathGeometry()?;
                let sink = path.Open()?;
                let simple: ID2D1SimplifiedGeometrySink = sink.cast()?;
                face.GetGlyphRunOutline(
                    run.fontEmSize,
                    run.glyphIndices,
                    Some(run.glyphAdvances),
                    Some(run.glyphOffsets),
                    run.glyphCount,
                    run.isSideways.as_bool(),
                    run.bidiLevel % 2 == 1,
                    &simple,
                )?;
                sink.Close()?;
                let place = Matrix3x2::translation(x, base);
                self.runs.lock().unwrap().push(Run {
                    shape: self.factory.CreateTransformedGeometry(&path, &place)?,
                    size: run.fontEmSize,
                    base,
                });
            }
            Ok(())
        }

        fn DrawUnderline(
            &self,
            _: *const core::ffi::c_void,
            _: f32,
            _: f32,
            _: *const DWRITE_UNDERLINE,
            _: Ref<IUnknown>,
        ) -> Result<()> {
            Ok(())
        }

        fn DrawStrikethrough(
            &self,
            _: *const core::ffi::c_void,
            _: f32,
            _: f32,
            _: *const DWRITE_STRIKETHROUGH,
            _: Ref<IUnknown>,
        ) -> Result<()> {
            Ok(())
        }

        /// The dots of a text that is cut.
        fn DrawInlineObject(
            &self,
            context: *const core::ffi::c_void,
            x: f32,
            y: f32,
            object: Ref<IDWriteInlineObject>,
            sideways: BOOL,
            right_to_left: BOOL,
            effect: Ref<IUnknown>,
        ) -> Result<()> {
            let Some(object) = object.as_ref() else {
                return Err(E_NOTIMPL.into());
            };
            let me: IDWriteTextRenderer = self.to_interface();
            let (sideways, back) = (sideways.as_bool(), right_to_left.as_bool());
            unsafe { object.Draw(Some(context), &me, x, y, sideways, back, effect.as_ref()) }
        }
    }

    pub fn draw(c: &Canvas, text: &str, r: Rect, style: &Text) -> Result<()> {
        unsafe {
            let factory = c.target.GetFactory()?;
            let shapes = ComObject::new(Shapes {
                factory: factory.clone(),
                bottom: r.y + r.h,
                runs: Mutex::default(),
            });
            let renderer: IDWriteTextRenderer = shapes.to_interface();
            let layout = c.layout(text, r.w, r.h, style)?;
            layout.Draw(None, &renderer, r.x, r.y)?;
            let runs = std::mem::take(&mut *shapes.runs.lock().unwrap());
            let round = D2D1_STROKE_STYLE_PROPERTIES {
                lineJoin: D2D1_LINE_JOIN_ROUND,
                miterLimit: 1.0,
                ..Default::default()
            };
            let round = factory.CreateStrokeStyle(&round, None)?;
            // Every edge first: none may cover the metal of the next letters.
            for run in &runs {
                // Half of it is under the metal.
                let width = 2.0 * (run.size * EDGE_WIDTH).max(0.75);
                let brush = c.paint(color(EDGE, 1.0));
                c.target.DrawGeometry(&run.shape, brush, width, &round);
            }
            let stops = METAL.map(|(position, rgb)| D2D1_GRADIENT_STOP {
                position,
                color: color(rgb, 1.0),
            });
            let stops = c.target.CreateGradientStopCollection(
                &stops,
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            )?;
            for run in &runs {
                let at = |y| Vector2 { x: r.x, y };
                let line = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                    // Capitals are about this high in every font.
                    startPoint: at(run.base - 0.71 * run.size),
                    endPoint: at(run.base),
                };
                let brush = c.target.CreateLinearGradientBrush(&line, None, &stops)?;
                c.target.FillGeometry(&run.shape, &brush, None);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::look::{READABLE, contrast, rgb};

    #[test]
    fn letters_show_on_any_wallpaper() {
        assert!(METAL.is_sorted_by_key(|m| m.0));
        for grey in 0..=255 {
            let wall = rgb(grey * 0x010101);
            for (_, metal) in METAL {
                let seen = contrast(rgb(metal), wall).max(contrast(rgb(EDGE), wall));
                assert!(seen >= 3.0, "{metal:06x} on {grey}");
            }
        }
        for (_, metal) in METAL {
            assert!(contrast(rgb(metal), rgb(EDGE)) >= READABLE);
        }
    }
}
