// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Shape clip figures and their transparent-canvas renderer.

use tiny_skia::{Color, FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Rect, Stroke, Transform};

use super::{Block, Error, Rendered, RenderedFrame, colour};

// ── shapes ───────────────────────────────────────────────────────────────────
//
// A shape clip is a figure and its paint; the compositor wants a picture, the
// same frame-sized transparent canvas a title gets, for the same reasons (see
// the module docs). The figure is centred on the canvas, so the clip's offset
// and rotation mean what they mean for a title, and `Rendered::block_*` is
// the figure's own box, for a monitor to outline.

/// The figures a shape clip can be. Mirrors the document's own list; this
/// crate does not depend on the document.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Figure {
    /// Four equal sides.
    Square,
    /// A disc.
    Circle,
    /// Equilateral, point up.
    Triangle,
    /// A slanted rectangle, leaning right.
    Parallelogram,
    /// A rectangle narrower at the top.
    Trapezoid,
    /// A horizontal rule.
    Line,
    /// A horizontal rule with a head on its right end.
    Arrow,
    /// Five points, one up.
    Star,
    /// Two rounded lobes over a point.
    Heart,
    /// Six equal sides, flat at the top and bottom.
    Hexagon,
    /// A square stood on its corner, taller than wide.
    Diamond,
}

/// Everything about a shape's look, in the document's terms: sizes are
/// fractions of the frame's height.
#[derive(Clone, PartialEq, Debug)]
pub struct ShapeStyle {
    /// Which figure.
    pub figure: Figure,
    /// The figure's longer side.
    pub size: f64,
    /// The inside's colour, `#rrggbb[aa]`; empty for an outline alone.
    pub fill: String,
    /// The outline's colour; a line or an arrow is drawn in this, falling
    /// back to `fill` when it is empty.
    pub stroke: String,
    /// The outline's thickness, and a line's or an arrow's own.
    pub stroke_width: f64,
}

/// Paints `style` centred on a `width` × `height` transparent canvas and
/// returns it PNG-encoded with the figure's box. The counterpart of
/// [`render`] for a shape.
pub fn render_shape(style: &ShapeStyle, width: u32, height: u32) -> Result<Rendered, Error> {
    let (canvas, block) = paint_shape(style, width, height)?;
    let png = canvas
        .encode_png()
        .map_err(|error| Error::Encode(error.to_string()))?;
    Ok(Rendered {
        png,
        width,
        height,
        // A shape is painted on the frame alone, as it always was.
        overscan: 1.0,
        block_width: block.0,
        block_height: block.1,
        block_dx: block.2,
        block_dy: block.3,
        words: Vec::new(),
    })
}

/// [`render_shape`], but the pixels rather than a PNG of them; the
/// counterpart of [`render_frame`].
pub fn render_shape_frame(
    style: &ShapeStyle,
    width: u32,
    height: u32,
) -> Result<RenderedFrame, Error> {
    let (canvas, block) = paint_shape(style, width, height)?;
    Ok(RenderedFrame {
        rgba: straight_rgba(&canvas),
        width,
        height,
        // A shape is painted on the frame alone, as it always was.
        overscan: 1.0,
        block_width: block.0,
        block_height: block.1,
        block_dx: block.2,
        block_dy: block.3,
        words: Vec::new(),
    })
}

/// tiny-skia keeps premultiplied pixels; a frame carries straight alpha.
pub(super) fn straight_rgba(canvas: &Pixmap) -> Vec<u8> {
    let mut rgba = Vec::with_capacity(canvas.pixels().len() * 4);
    for pixel in canvas.pixels() {
        let straight = pixel.demultiply();
        rgba.extend_from_slice(&[
            straight.red(),
            straight.green(),
            straight.blue(),
            straight.alpha(),
        ]);
    }
    rgba
}

/// The canvas with the figure on it, and the figure's box.
fn paint_shape(style: &ShapeStyle, width: u32, height: u32) -> Result<(Pixmap, Block), Error> {
    let mut canvas = Pixmap::new(width, height).ok_or(Error::Canvas(width, height))?;
    let frame_h = height as f32;
    let size = (style.size.clamp(0.01, 2.0) as f32) * frame_h;
    // The outline's thickness in pixels, never under a pixel once it is
    // asked for at all, so a hairline at 480p is still a line.
    let rule = {
        let asked = (style.stroke_width.max(0.0) as f32) * frame_h;
        if asked > 0.0 { asked.max(1.0) } else { 0.0 }
    };
    let cx = width as f32 / 2.0;
    let cy = frame_h / 2.0;

    // The figure's own box, before any outline: (w, h), centred.
    let (w, h) = match style.figure {
        Figure::Square | Figure::Circle => (size, size),
        Figure::Triangle => (size, size * 0.866),
        Figure::Parallelogram | Figure::Trapezoid => (size, size * 0.6),
        Figure::Line => (size, rule),
        Figure::Arrow => (size, (rule * 4.0).max(size * 0.18)),
        // a star's points reach the top, its lower two a little short of a full circle
        Figure::Star => (size, size * 0.905),
        Figure::Heart => (size, size * 0.9),
        Figure::Hexagon => (size, size * 0.866),
        Figure::Diamond => (size * 0.75, size),
    };
    let (left, top) = (cx - w / 2.0, cy - h / 2.0);
    let (right, bottom) = (left + w, top + h);

    let mut path = PathBuilder::new();
    let closed = match style.figure {
        Figure::Square => {
            path.push_rect(
                Rect::from_ltrb(left, top, right, bottom).ok_or(Error::Canvas(width, height))?,
            );
            true
        }
        Figure::Circle => {
            path.push_circle(cx, cy, size / 2.0);
            true
        }
        Figure::Triangle => {
            path.move_to(cx, top);
            path.line_to(right, bottom);
            path.line_to(left, bottom);
            path.close();
            true
        }
        Figure::Parallelogram => {
            let lean = w * 0.2;
            path.move_to(left + lean, top);
            path.line_to(right, top);
            path.line_to(right - lean, bottom);
            path.line_to(left, bottom);
            path.close();
            true
        }
        Figure::Trapezoid => {
            let inset = w * 0.2;
            path.move_to(left + inset, top);
            path.line_to(right - inset, top);
            path.line_to(right, bottom);
            path.line_to(left, bottom);
            path.close();
            true
        }
        Figure::Line => {
            path.move_to(left + rule / 2.0, cy);
            path.line_to(right - rule / 2.0, cy);
            false
        }
        Figure::Star => {
            // ten corners round the middle, out to the points and in between them
            let outer = size / 2.0;
            let middle = top + outer;
            for i in 0..10 {
                let reach = if i % 2 == 0 { outer } else { outer * 0.4 };
                let turn = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::PI / 5.0;
                let (x, y) = (cx + reach * turn.cos(), middle + reach * turn.sin());
                if i == 0 {
                    path.move_to(x, y);
                } else {
                    path.line_to(x, y);
                }
            }
            path.close();
            true
        }
        Figure::Heart => {
            // down from the dip to each side, round each lobe, and to the point
            path.move_to(cx, bottom);
            path.cubic_to(
                cx - w * 0.1,
                bottom - h * 0.2,
                left,
                top + h * 0.6,
                left,
                top + h * 0.32,
            );
            path.cubic_to(
                left,
                top + h * 0.05,
                cx - w * 0.12,
                top - h * 0.02,
                cx,
                top + h * 0.22,
            );
            path.cubic_to(
                cx + w * 0.12,
                top - h * 0.02,
                right,
                top + h * 0.05,
                right,
                top + h * 0.32,
            );
            path.cubic_to(
                right,
                top + h * 0.6,
                cx + w * 0.1,
                bottom - h * 0.2,
                cx,
                bottom,
            );
            path.close();
            true
        }
        Figure::Hexagon => {
            let quarter = w / 4.0;
            path.move_to(left + quarter, top);
            path.line_to(right - quarter, top);
            path.line_to(right, cy);
            path.line_to(right - quarter, bottom);
            path.line_to(left + quarter, bottom);
            path.line_to(left, cy);
            path.close();
            true
        }
        Figure::Diamond => {
            path.move_to(cx, top);
            path.line_to(right, cy);
            path.line_to(cx, bottom);
            path.line_to(left, cy);
            path.close();
            true
        }
        Figure::Arrow => {
            // The head's arms are the box's half-height long, at 45°, so the
            // head is as tall as the box says and the shaft stops short of
            // the tip by what the stroke's round cap adds.
            let arm = h / 2.0;
            let tip = right - rule / 2.0;
            path.move_to(left + rule / 2.0, cy);
            path.line_to(tip, cy);
            path.move_to(tip - arm, cy - arm);
            path.line_to(tip, cy);
            path.line_to(tip - arm, cy + arm);
            false
        }
    };
    let Some(path) = path.finish() else {
        return Ok((canvas, (0, 0, 0, 0)));
    };

    let stroke = |colour: Color| {
        let mut paint = Paint::default();
        paint.set_color(colour);
        paint.anti_alias = true;
        paint
    };
    let line_style = |width: f32| Stroke {
        width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };

    let fill = colour(&style.fill);
    let edge = colour(&style.stroke);
    if closed {
        if let Some(fill) = fill {
            canvas.fill_path(
                &path,
                &stroke(fill),
                FillRule::Winding,
                Transform::identity(),
                None,
            );
        }
        if rule > 0.0
            && let Some(edge) = edge
        {
            canvas.stroke_path(
                &path,
                &stroke(edge),
                &line_style(rule),
                Transform::identity(),
                None,
            );
        }
    } else if rule > 0.0
        && let Some(ink) = edge.or(fill)
    {
        // A line or an arrow is all stroke, in the outline's colour when
        // one is set, else the fill's.
        canvas.stroke_path(
            &path,
            &stroke(ink),
            &line_style(rule),
            Transform::identity(),
            None,
        );
    }

    // The box the monitor outlines: the figure, plus the outline that
    // straddles its edge.
    let grown = if closed && rule > 0.0 && edge.is_some() {
        rule
    } else {
        0.0
    };
    let block = (
        (w + grown).ceil().max(1.0) as u32,
        (h + grown).ceil().max(1.0) as u32,
        0,
        0,
    );
    Ok((canvas, block))
}

