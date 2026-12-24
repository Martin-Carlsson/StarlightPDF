//! SVG path data as path construction operators (SVG 2, 9.3; ISO 32000-2:2020, 8.5.2).

use super::super::display::decimal;
use super::{FARTHEST, arc, measured};

/// Where the path is drawn to.
#[derive(Default)]
struct Pen {
    /// The current point.
    at: Point,
    /// The last control point, after a cubic curve.
    cubic: Option<Point>,
    /// The operators.
    out: String,
    /// The control point, after a quadratic curve.
    quadratic: Option<Point>,
    /// Where the subpath starts.
    start: Point,
}

impl Pen {
    /// Draws an arc to `to`, turned by `rotation` degrees (SVG 2, 9.5.1).
    fn arc(&mut self, radii: Point, rotation: i128, flags: [bool; 2], to: Point) -> Option<()> {
        let [across, down] = radii.map(i128::saturating_abs);
        if to == self.at {
            return Some(());
        }
        if across == 0 || down == 0 {
            self.push(&[to], "l");
            return Some(());
        }
        for curve in arc::curves([self.at, to], [across, down], rotation, flags)? {
            self.push(&curve, "c");
        }
        Some(())
    }

    /// Draws one set of `command`'s arguments from `text`; `None` where they do not parse or go
    /// past [`FARTHEST`].
    fn draw(&mut self, command: u8, text: &mut Text<'_>) -> Option<()> {
        let from = if command.is_ascii_lowercase() {
            self.at
        } else {
            [0; 2]
        };
        let (cubic, quadratic) = (self.cubic.take(), self.quadratic.take());
        let to = match command.to_ascii_uppercase() {
            b'M' => {
                let to = text.point(from)?;
                self.start = to;
                self.push(&[to], "m");
                to
            }
            b'L' => {
                let to = text.point(from)?;
                self.push(&[to], "l");
                to
            }
            b'H' => {
                let ([across, _], [_, down]) = (from, self.at);
                let to = within([[across, 0], [text.number()?, down]])?;
                self.push(&[to], "l");
                to
            }
            b'V' => {
                let ([_, down], [across, _]) = (from, self.at);
                let to = within([[0, down], [across, text.number()?]])?;
                self.push(&[to], "l");
                to
            }
            letter @ (b'C' | b'S') => {
                let first = if letter == b'C' {
                    text.point(from)?
                } else {
                    self.mirrored(cubic)?
                };
                let second = text.point(from)?;
                let to = text.point(from)?;
                self.push(&[first, second, to], "c");
                self.cubic = Some(second);
                to
            }
            letter @ (b'Q' | b'T') => {
                let control = if letter == b'Q' {
                    text.point(from)?
                } else {
                    self.mirrored(quadratic)?
                };
                let to = text.point(from)?;
                self.push(&[toward(self.at, control), toward(to, control), to], "c");
                self.quadratic = Some(control);
                to
            }
            b'A' => {
                let radii = [text.number()?, text.number()?];
                let rotation = text.number()?;
                let flags = [text.flag()?, text.flag()?];
                let to = text.point(from)?;
                self.arc(radii, rotation, flags, to)?;
                to
            }
            _ => return None,
        };
        self.at = to;
        Some(())
    }

    /// `control` mirrored in the current point, which none is (SVG 2, 9.3.6, 9.3.7).
    fn mirrored(&self, control: Option<Point>) -> Option<Point> {
        let twice = self.at.map(|part| part.saturating_mul(2));
        within([twice, control.unwrap_or(self.at).map(i128::saturating_neg)])
    }

    /// Appends the operator `name` on `points`.
    fn push(&mut self, points: &[Point], name: &str) {
        for &number in points.as_flattened() {
            self.out.push_str(&decimal(number));
            self.out.push(' ');
        }
        self.out.push_str(name);
        self.out.push('\n');
    }
}

/// A point, across and down, in fixed point.
pub(super) type Point = [i128; 2];

/// Path data left to read.
struct Text<'data>(&'data str);

impl Text<'_> {
    /// Takes `character` where it is next.
    fn eat(&mut self, character: char) -> bool {
        let rest = self.0.strip_prefix(character);
        self.0 = rest.unwrap_or(self.0);
        rest.is_some()
    }

    /// The next flag of an arc.
    fn flag(&mut self) -> Option<bool> {
        let _comma = self.separator();
        let set = self.eat('1');
        (set || self.eat('0')).then_some(set)
    }

    /// Whether another set of arguments follows; `None` where only a comma does.
    fn more(&mut self) -> Option<bool> {
        let comma = self.separator();
        let more = self
            .0
            .starts_with(|next: char| next.is_ascii_digit() || matches!(next, '+' | '-' | '.'));
        (more || !comma).then_some(more)
    }

    /// The next number, after a separator (SVG 2, 9.3.9).
    fn number(&mut self) -> Option<i128> {
        let _comma = self.separator();
        let bytes = self.0.as_bytes();
        let digits = |from: usize| {
            let rest = bytes.get(from..).unwrap_or_default();
            let count = rest.iter().take_while(|byte| byte.is_ascii_digit()).count();
            (count > 0).then(|| from.saturating_add(count))
        };
        let signed = |from: usize| {
            let sign = matches!(bytes.get(from), Some(b'+' | b'-'));
            from.saturating_add(usize::from(sign))
        };
        let start = signed(0);
        let whole = digits(start);
        let point = whole.unwrap_or(start);
        let mantissa = if bytes.get(point) == Some(&b'.') {
            digits(point.saturating_add(1))?
        } else {
            whole?
        };
        let exponent = matches!(bytes.get(mantissa), Some(b'e' | b'E'))
            .then(|| digits(signed(mantissa.saturating_add(1))))
            .flatten();
        let (number, rest) = self.0.split_at_checked(exponent.unwrap_or(mantissa))?;
        self.0 = rest;
        measured(number.parse().ok()?)
    }

    /// The next two numbers as a point from `from`.
    fn point(&mut self, from: Point) -> Option<Point> {
        let to = [self.number()?, self.number()?];
        within([from, to])
    }

    /// Passes over white space and a comma; whether there was one.
    fn separator(&mut self) -> bool {
        self.space();
        let comma = self.eat(',');
        self.space();
        comma
    }

    /// Passes over white space.
    const fn space(&mut self) {
        self.0 = self.0.trim_ascii_start();
    }
}

/// The operators that construct the path `data`; `None` where it does not parse, is empty or goes
/// past [`FARTHEST`].
pub(super) fn operators(data: &str) -> Option<String> {
    let (mut pen, mut text) = (Pen::default(), Text(data));
    text.space();
    if !text.0.starts_with(['M', 'm']) {
        return None;
    }
    while let Some((&letter, _)) = text.0.as_bytes().split_first() {
        text.0 = text.0.get(1..)?;
        text.space();
        if matches!(letter, b'Z' | b'z') {
            pen.push(&[], "h");
            (pen.at, pen.cubic, pen.quadratic) = (pen.start, None, None);
            continue;
        }
        if text.0.starts_with(',') {
            return None;
        }
        let mut command = letter;
        loop {
            pen.draw(command, &mut text)?;
            // A moveto's further points are lines (SVG 2, 9.3.3).
            command = match command {
                b'M' => b'L',
                b'm' => b'l',
                same => same,
            };
            if !text.more()? {
                break;
            }
        }
    }
    Some(pen.out)
}

/// The point two thirds of the way from `from` to `control`: the quadratic curve's control point
/// as a cubic's.
fn toward(from: Point, control: Point) -> Point {
    let ([across, down], [aside, below]) = (from, control);
    [(across, aside), (down, below)].map(|(near, far)| {
        let way = far.saturating_sub(near).saturating_mul(2);
        near.saturating_add(way.checked_div(3).unwrap_or_default())
    })
}

/// The sum of `points`; `None` past [`FARTHEST`].
fn within(points: [Point; 2]) -> Option<Point> {
    let [[across, down], [aside, below]] = points;
    let sum = [across.saturating_add(aside), down.saturating_add(below)];
    sum.iter()
        .all(|part| part.saturating_abs() <= FARTHEST)
        .then_some(sum)
}
