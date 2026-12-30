//! Normal appearances of the annotations added here (ISO 32000-2:2020, 12.5.5).

use super::{AnnotationKind, LineEnding, Shape, default_colour, number};
use crate::drawing::BlendMode;
use crate::overlay::{Data, Object};
use crate::page::append::state;
use crate::page::display::{Affine, SCALE, decimal, product};
use crate::page::path::coloured;
use crate::page::path::data::operators;

/// The most teeth of a squiggly appearance's lines together, each line at least one.
const ALL_TEETH: usize = 4096;

/// An arrowhead's length (ISO 32000-2:2020, 12.5.6.7).
const ARROW_LENGTH: i128 = 9 * SCALE;

/// Half an arrowhead's width.
const ARROW_WIDTH: i128 = 9 * (SCALE >> 2_u32);

/// Half a point.
const HALF: i128 = SCALE >> 1_u32;

/// Each note icon's name and drawing, original to this library: SVG path data in its 20 point
/// square (ISO 32000-2:2020, 12.5.6.4, Table 175).
pub(super) const ICONS: [(&str, &str); 7] = [
    (
        "Comment",
        "M 5 6 L 15 6 L 15 12 L 10 12 L 7 15 L 7 12 L 5 12 Z",
    ),
    (
        "Help",
        "M 7 7.5 A 3 3 0 1 1 10 10.5 L 10 12 M 10 14.5 L 10 15",
    ),
    ("Insert", "M 5 14 L 10 6 L 15 14"),
    (
        "Key",
        "M 5 10 A 2.5 2.5 0 1 1 10 10 A 2.5 2.5 0 1 1 5 10 Z M 10 10 L 16 10 L 16 13 M 13.5 10 L 13.5 12.5",
    ),
    (
        "NewParagraph",
        "M 5 15 L 5 6 L 11 15 L 11 6 M 13 9 L 15 6 L 17 9",
    ),
    ("Note", "M 5 6 L 15 6 M 5 10 L 15 10 M 5 14 L 12 14"),
    (
        "Paragraph",
        "M 10 15 L 10 5 M 13 15 L 13 5 M 14 5 L 9 5 A 2.5 2.5 0 0 0 9 10 L 10 10",
    ),
];

/// Parts of a quadrilateral's height, by which bands across it are placed.
const PARTS: i128 = 32;

/// The most teeth of a squiggly line.
const TEETH: i128 = 256;

/// The normal appearance of `shape`, on a page displayed through `matrix`, in the box `bounds` of
/// default user space; `None` where a coordinate overflows or goes past what a path takes.
pub(super) fn appearance(shape: &Shape, matrix: &Affine, bounds: &[i128; 4]) -> Option<Object> {
    let mut out = String::new();
    for number in matrix {
        out.push_str(&decimal(*number));
        out.push(' ');
    }
    out.push_str("cm\n");
    let multiplied = shape.kind == AnnotationKind::Highlight;
    let mut resources = Vec::new();
    if shape.opacity < 1.0_f64 || multiplied {
        let blend = if multiplied {
            BlendMode::Multiply
        } else {
            BlendMode::Normal
        };
        let states = vec![(b"GS".to_vec(), state(shape.opacity, blend))];
        resources.push((b"ExtGState".to_vec(), Object::Dictionary(states)));
        out.push_str("/GS gs\n");
    }
    drawn(shape, &mut out)?;
    let entries = vec![
        (b"Type".to_vec(), Object::Name(b"XObject".to_vec())),
        (b"Subtype".to_vec(), Object::Name(b"Form".to_vec())),
        (
            b"BBox".to_vec(),
            Object::Array(bounds.iter().map(|value| number(*value)).collect()),
        ),
        (b"Resources".to_vec(), Object::Dictionary(resources)),
    ];
    Some(Object::Stream(
        entries,
        Box::new(Data::Bytes(out.into_bytes().into())),
    ))
}

/// The points of the arrowhead `ending` at the end of the line from `from` to `to`.
///
/// A side, the tip and the other side; none for no ending or where they meet; `None` where a
/// coordinate overflows.
pub(super) fn arrow(ending: LineEnding, from: [i128; 2], to: [i128; 2]) -> Option<Vec<i128>> {
    let ([across, down], [tip_x, tip_y]) = (from, to);
    let (wide, tall) = (tip_x.checked_sub(across)?, tip_y.checked_sub(down)?);
    let squared = |part: i128| part.unsigned_abs().checked_mul(part.unsigned_abs());
    let length = i128::try_from(squared(wide)?.checked_add(squared(tall)?)?.isqrt()).ok()?;
    if length == 0 || ending == LineEnding::Plain {
        return Some(Vec::new());
    }
    let unit = |part: i128| part.checked_mul(SCALE)?.checked_div(length);
    let (unit_x, unit_y) = (unit(wide)?, unit(tall)?);
    let base_x = tip_x.checked_sub(product(unit_x, ARROW_LENGTH)?)?;
    let base_y = tip_y.checked_sub(product(unit_y, ARROW_LENGTH)?)?;
    let (side_x, side_y) = (product(unit_y, ARROW_WIDTH)?, product(unit_x, ARROW_WIDTH)?);
    Some(vec![
        base_x.checked_sub(side_x)?,
        base_y.checked_add(side_y)?,
        tip_x,
        tip_y,
        base_x.checked_add(side_x)?,
        base_y.checked_sub(side_y)?,
    ])
}

/// Appends to `out` the operators that draw `shape`, in page coordinates as displayed.
fn drawn(shape: &Shape, out: &mut String) -> Option<()> {
    let paint = if shape.colour.is_empty() {
        default_colour(shape.kind)
    } else {
        &shape.colour
    };
    let fill = coloured(paint, ["rg", "k"])?;
    let stroke = coloured(paint, ["RG", "K"])?;
    let [left, top, right, bottom] = shape.rect;
    match shape.kind {
        AnnotationKind::Highlight
        | AnnotationKind::Squiggly
        | AnnotationKind::Strikeout
        | AnnotationKind::Underline => {
            out.push_str(&fill);
            let quads = shape.quads.as_chunks::<8>().0;
            for quad in quads {
                marked(out, (shape.kind, quads.len()), quad)?;
            }
            out.push_str("f\n");
        }
        AnnotationKind::Note => {
            out.push_str(&fill);
            out.push_str("0 G\n1 0 0 1 ");
            out.push_str(&decimal(left));
            out.push(' ');
            out.push_str(&decimal(top));
            out.push_str(" cm\n1 1 18 18 re\nB\n1.5 w 1 J 1 j\n");
            let name = String::from_utf8_lossy(&shape.icon);
            let icon = ICONS
                .iter()
                .find(|entry| entry.0 == name)
                .map_or("M 5 6 L 15 6 M 5 10 L 15 10 M 5 14 L 12 14", |entry| {
                    entry.1
                });
            out.push_str(&operators(icon)?);
            out.push_str("S\n");
        }
        AnnotationKind::Ellipse | AnnotationKind::Rectangle
            if right.checked_sub(left)? <= SCALE || bottom.checked_sub(top)? <= SCALE =>
        {
            // Too thin for a border inscribed in it: all of it.
            let sides = [
                left,
                top,
                right.checked_sub(left)?,
                bottom.checked_sub(top)?,
            ];
            out.push_str(&fill);
            out.push_str(&sides.map(decimal).join(" "));
            out.push_str(" re\nf\n");
        }
        AnnotationKind::Rectangle => {
            out.push_str(&stroke);
            let numbers = [
                left.checked_add(HALF)?,
                top.checked_add(HALF)?,
                right.checked_sub(left)?.checked_sub(SCALE)?,
                bottom.checked_sub(top)?.checked_sub(SCALE)?,
            ];
            out.push_str("1 j\n");
            for value in numbers {
                out.push_str(&decimal(value));
                out.push(' ');
            }
            out.push_str("re\nS\n");
        }
        AnnotationKind::Ellipse => {
            out.push_str(&stroke);
            let middle = top.checked_add(bottom)?.checked_div(2)?;
            let radius =
                |near: i128, far: i128| far.checked_sub(near)?.checked_div(2)?.checked_sub(HALF);
            let [near, far, across, down, level] = [
                left.checked_add(HALF)?,
                right.checked_sub(HALF)?,
                radius(left, right)?,
                radius(top, bottom)?,
                middle,
            ]
            .map(decimal);
            let path = format!(
                "M {near} {level} A {across} {down} 0 1 0 {far} {level} A {across} {down} 0 1 0 {near} {level} Z"
            );
            out.push_str(&operators(&path)?);
            out.push_str("S\n");
        }
        AnnotationKind::Ink
        | AnnotationKind::Line
        | AnnotationKind::Polygon
        | AnnotationKind::Polyline => stroked(out, shape, &stroke)?,
        AnnotationKind::FileAttachment
        | AnnotationKind::FreeText
        | AnnotationKind::Link
        | AnnotationKind::Media
        | AnnotationKind::Model3d
        | AnnotationKind::Other
        | AnnotationKind::Popup
        | AnnotationKind::Redact
        | AnnotationKind::RubberStamp
        | AnnotationKind::Widget => {}
    }
    Some(())
}

/// Appends to `out` the area text markup of `kind` paints on the quadrilateral `quad`.
///
/// All of it, a band under its middle or at it, or a zigzag in its bottom quarter, of the
/// `count` quadrilaterals' share of [`ALL_TEETH`] (ISO 32000-2:2020, 12.5.6.10).
fn marked(
    out: &mut String,
    (kind, count): (AnnotationKind, usize),
    quad: &[i128; 8],
) -> Option<()> {
    let [
        top_x,
        top_y,
        top_far_x,
        top_far_y,
        bottom_x,
        bottom_y,
        far_x,
        far_y,
    ] = *quad;
    let between = |near: i128, far: i128, part: i128, parts: i128| {
        near.checked_add(
            far.checked_sub(near)?
                .checked_mul(part)?
                .checked_div(parts)?,
        )
    };
    // The point `along` parts of `parts` from the left edge, `up` of `PARTS` from the bottom.
    let at = |along: i128, parts: i128, up: i128| {
        let (low_x, low_y) = (
            between(bottom_x, far_x, along, parts)?,
            between(bottom_y, far_y, along, parts)?,
        );
        let (high_x, high_y) = (
            between(top_x, top_far_x, along, parts)?,
            between(top_y, top_far_y, along, parts)?,
        );
        Some([
            between(low_x, high_x, up, PARTS)?,
            between(low_y, high_y, up, PARTS)?,
        ])
    };
    let band = |from: i128, to: i128| {
        Some(
            [
                at(0, 1, from)?,
                at(1, 1, from)?,
                at(1, 1, to)?,
                at(0, 1, to)?,
            ]
            .as_flattened()
            .to_vec(),
        )
    };
    let points = match kind {
        AnnotationKind::Highlight => band(0, PARTS)?,
        AnnotationKind::Underline => band(3, 5)?,
        AnnotationKind::Strikeout => band(15, 17)?,
        AnnotationKind::Squiggly => {
            let extent = |from: [i128; 2], to: [i128; 2]| {
                let ([one, two], [three, four]) = (from, to);
                Some(
                    three
                        .checked_sub(one)?
                        .saturating_abs()
                        .max(four.checked_sub(two)?.saturating_abs()),
                )
            };
            let long = extent([bottom_x, bottom_y], [far_x, far_y])?;
            let tall = extent([bottom_x, bottom_y], [top_x, top_y])?;
            let share = ALL_TEETH.checked_div(count).unwrap_or(ALL_TEETH);
            let most = i128::try_from(share).ok()?.clamp(1, TEETH);
            let teeth = long
                .checked_mul(4)?
                .checked_div(tall)
                .unwrap_or(1)
                .clamp(1, most);
            let (mut upper, mut lower) = (Vec::new(), Vec::new());
            for tooth in 0..=teeth {
                let crest = tooth.unsigned_abs().is_multiple_of(2);
                upper.extend(at(tooth, teeth, if crest { 8 } else { 2 })?);
                lower.extend(at(tooth, teeth, if crest { 6 } else { 0 })?);
            }
            for pair in lower.as_chunks::<2>().0.iter().rev() {
                upper.extend(pair);
            }
            upper
        }
        AnnotationKind::Ellipse
        | AnnotationKind::FileAttachment
        | AnnotationKind::FreeText
        | AnnotationKind::Ink
        | AnnotationKind::Line
        | AnnotationKind::Link
        | AnnotationKind::Media
        | AnnotationKind::Model3d
        | AnnotationKind::Note
        | AnnotationKind::Other
        | AnnotationKind::Polygon
        | AnnotationKind::Polyline
        | AnnotationKind::Popup
        | AnnotationKind::Rectangle
        | AnnotationKind::Redact
        | AnnotationKind::RubberStamp
        | AnnotationKind::Widget => return Some(()),
    };
    traced(out, &points, true);
    Some(())
}

/// Appends to `out` the path of `shape`, a line, polyline, polygon or ink, and its arrowhead,
/// stroked in `stroke`; nothing without a path.
fn stroked(out: &mut String, shape: &Shape, stroke: &str) -> Option<()> {
    let Some(last) = shape.runs.last() else {
        return Some(());
    };
    out.push_str(stroke);
    out.push_str("1 J 1 j\n");
    for run in &shape.runs {
        traced(out, run, shape.kind == AnnotationKind::Polygon);
    }
    if let Some(&[from_x, from_y, to_x, to_y]) = last.last_chunk::<4>() {
        let points = arrow(shape.ending, [from_x, from_y], [to_x, to_y])?;
        if !points.is_empty() {
            traced(out, &points, shape.ending == LineEnding::ClosedArrow);
        }
    }
    out.push_str("S\n");
    Some(())
}

/// Appends to `out` the path through the x, y pairs `points`, closed where `closed`.
fn traced(out: &mut String, points: &[i128], closed: bool) {
    for (index, pair) in points.as_chunks::<2>().0.iter().enumerate() {
        for value in pair {
            out.push_str(&decimal(*value));
            out.push(' ');
        }
        out.push_str(if index == 0 { "m\n" } else { "l\n" });
    }
    if closed {
        out.push_str("h\n");
    }
}
