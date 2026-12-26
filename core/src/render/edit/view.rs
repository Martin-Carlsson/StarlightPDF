//! What a page shows: characters, where they come from and how they are grouped
//! (ISO 32000-2:2020, 9.4.4).

use crate::render::fixed::Fixed;
use crate::render::geometry::Point;
use crate::render::grouping::{Glyph, Groups, Item, LineGroup};
use crate::render::origins::{Origin, Origins, Show};
use crate::render::text::Settings;

/// A code shown or to show.
#[derive(Clone, Copy)]
pub(super) struct Mark {
    /// Its advance, `divisor` units an em.
    pub advance: Fixed,
    /// The units an em of its font.
    pub divisor: Fixed,
    /// The font it is drawn in, by its index; none for that of what it stands beside.
    pub font: Option<usize>,
    /// Its bytes, then zeros.
    pub given: [u8; 4],
    /// How many bytes it has.
    pub length: usize,
    /// How far up it moves, `divisor` units an em (9.6.4).
    pub rise: Fixed,
    /// Whether `Tw` widens it (9.3.3).
    pub spaced: bool,
}

impl Mark {
    /// Its bytes.
    pub(super) fn bytes(&self) -> &[u8] {
        self.given.get(..self.length).unwrap_or_default()
    }

    /// How far it moves on in text space at `size` in `settings`, and `extra` more (9.4.4).
    pub(super) fn moves(&self, settings: &Settings, size: Fixed, extra: Fixed) -> Point {
        let scaled = |value: Fixed| value.times(size).over(self.divisor).unwrap_or_default();
        Point {
            across: scaled(self.advance).plus(extra).times(settings.scale),
            down: scaled(self.rise),
        }
    }

    /// What `settings` add to its advance (9.3.2, 9.3.3).
    pub(super) const fn spacing(&self, settings: &Settings) -> Fixed {
        if self.spaced {
            settings.character.plus(settings.word)
        } else {
            settings.character
        }
    }
}

/// What a page shows.
pub(super) struct View<'page> {
    /// The characters, in content order.
    pub glyphs: &'page [Glyph],
    /// They, by paragraph and line.
    pub groups: &'page Groups,
    /// Where they come from.
    pub origins: &'page Origins,
}

impl<'page> View<'page> {
    /// The glyphs of the blanks `range`.
    pub(super) fn blanks(&self, [first, past]: [usize; 2]) -> impl Iterator<Item = usize> {
        let held = self.groups.blanks.get(first..past).unwrap_or_default();
        held.iter().map(|member| member.glyph)
    }

    /// The items of the paragraph at `index`, with the spaces at its ends, first and past the last.
    pub(super) fn items(&self, index: usize) -> [usize; 2] {
        let lines = self.lines(index);
        let (Some(first), Some(last)) = (lines.first(), lines.last()) else {
            return [0; 2];
        };
        let shown = |[start, past]: [usize; 2]| usize::from(start != past);
        [
            first.items[0].saturating_sub(shown(first.leading)),
            last.items[1].saturating_add(shown(last.trailing)),
        ]
    }

    /// The lines of the paragraph at `index`.
    pub(super) fn lines(&self, index: usize) -> &'page [LineGroup] {
        let [first, past] = self
            .groups
            .paragraphs
            .get(index)
            .copied()
            .unwrap_or_default();
        self.groups.lines.get(first..past).unwrap_or_default()
    }

    /// The code of `glyph`.
    pub(super) fn mark(&self, glyph: usize) -> Option<Mark> {
        let (origin, show) = self.origin(glyph)?;
        Some(Mark {
            advance: origin.code.advance,
            divisor: show.settings.font.as_ref()?.divisor(),
            font: None,
            given: origin.padded,
            length: origin.code.length,
            rise: origin.code.rise,
            spaced: origin.code.spaced,
        })
    }

    /// Where `glyph` comes from.
    pub(super) fn origin(&self, glyph: usize) -> Option<(&'page Origin, &'page Show)> {
        let origin = self.origins.of.get(glyph)?;
        Some((origin, self.origins.shows.get(origin.show)?))
    }

    /// The text of `item`.
    pub(super) fn text(&self, item: Option<&Item>) -> &'page str {
        match item {
            Some(&Item::Character(member)) => self
                .glyphs
                .get(member.glyph)
                .map_or("", |glyph| &glyph.text),
            Some(&Item::Space(_)) => " ",
            None => "\n",
        }
    }
}
