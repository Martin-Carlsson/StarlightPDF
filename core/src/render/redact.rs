//! Removing what lies under redaction marks, then the marks (ISO 32000-2:2020, 12.5.6.23).

mod cut;
mod gap;
mod glyph;
mod image;
pub(crate) mod marks;
mod mesh;
pub(crate) mod page;
mod shared;
mod stretch;
mod structure;
mod walk;
