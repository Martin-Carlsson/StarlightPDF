//! Fonts.
//!
//! # Font names
//!
//! A font name is a standard 14 font's, such as `Helvetica`, or the PostScript name, [`FontInfo::base_font`], of a
//! font in the document, such as one from [`Document::add_font`](crate::document::Document::add_font), which goes
//! before a standard one of its name.

use alloc::sync::Arc;

#[cfg(feature = "rendering")]
use crate::embedding::File;
#[cfg(feature = "rendering")]
use crate::input::Source;
use crate::names::names;
use crate::output::Sink;
use crate::overlay::Overlay;
#[cfg(feature = "rendering")]
use crate::overlay::fonts;
#[cfg(feature = "rendering")]
use crate::store::Store;
use crate::{ErrorCode, PdfError};

/// The operation errors name.
pub(crate) const ADD: &str = "Document::add_font";

/// Options for [`Document::add_font`](crate::document::Document::add_font).
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct AddFontOptions {
    /// Embed the whole font instead of the glyphs used, as a font whose `fsType` allows no subset is
    /// anyway; also what was drawn before, where the font was added before.
    pub whole: bool,
}

/// A font the document uses, such as one from [`Document::add_font`](crate::document::Document::add_font).
#[derive(Clone, Debug)]
pub struct Font {
    /// Its PostScript name.
    #[cfg(feature = "rendering")]
    name: Arc<str>,
    /// The document's changes, which hold it.
    overlay: Arc<Overlay>,
}

impl Font {
    /// The font's properties.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::CapabilityMissing`] without rendering built in, [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`].
    pub fn info(&self) -> Result<FontInfo, PdfError> {
        /// The operation.
        const INFO: &str = "Font::info";
        self.overlay.ensure_open(INFO)?;
        #[cfg(feature = "rendering")]
        {
            let added = fonts::find(&self.overlay, &self.name)
                .ok_or_else(|| PdfError::new(ErrorCode::StaleHandle, INFO))?;
            Ok(FontInfo {
                base_font: self.name.as_ref().into(),
                embedded: true,
                kind: FontKind::Type0,
                subset: !added.is_whole(),
            })
        }
        #[cfg(not(feature = "rendering"))]
        Err(PdfError::new(ErrorCode::CapabilityMissing, INFO))
    }

    /// Writes the embedded font program.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`].
    pub fn write_to(&self, sink: &Sink, options: &WriteFontOptions) -> Result<(), PdfError> {
        let _: &Sink = sink;
        let _: &WriteFontOptions = options;
        Err(PdfError::new(ErrorCode::NotImplemented, "Font::write_to"))
    }
}

/// A font program format to write.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub enum FontFormat {
    /// Wrapped as an OpenType file.
    OpenType,
    /// The embedded program as stored.
    #[default]
    Original,
}

names!(FontFormat { OpenType, Original });

/// A font's properties.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct FontInfo {
    /// The PostScript name (`BaseFont`).
    pub base_font: String,
    /// The program is embedded.
    pub embedded: bool,
    /// The kind.
    pub kind: FontKind,
    /// Only the glyphs used are embedded.
    pub subset: bool,
}

/// The kind of a font (ISO 32000-2:2020, 9.5).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum FontKind {
    /// TrueType.
    TrueType,
    /// Composite.
    Type0,
    /// Type 1, including multiple master.
    Type1,
    /// Glyphs defined by content streams.
    Type3,
}

names!(FontKind {
    TrueType,
    Type0,
    Type1,
    Type3
});

/// The fonts a document uses, one at a time.
#[derive(Clone, Debug)]
pub struct Fonts {
    /// Reference to the shared state.
    _shared: Arc<()>,
}

impl Fonts {
    /// The next font, or `None` after the last.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`].
    pub fn next(&self) -> Result<Option<Font>, PdfError> {
        Err(PdfError::new(ErrorCode::NotImplemented, "Fonts::next"))
    }
}

/// Options for [`Font::write_to`].
#[derive(Clone, Copy, Debug, Default)]
#[non_exhaustive]
pub struct WriteFontOptions {
    /// The format.
    pub format: FontFormat,
}

/// Adds the font file in `source` to the document of `store` and `overlay`.
///
/// # Errors
///
/// As [`File::read`] and [`fonts::add`].
#[cfg(feature = "rendering")]
pub(crate) fn add(
    (store, overlay): (&Arc<Store>, &Arc<Overlay>),
    source: &Source,
    options: &AddFontOptions,
) -> Result<Font, PdfError> {
    let file = File::read(store, source, ADD)?;
    let name = Arc::clone(file.name());
    fonts::add(overlay, store.objects(ADD), file, options.whole)?;
    Ok(Font {
        name,
        overlay: Arc::clone(overlay),
    })
}
