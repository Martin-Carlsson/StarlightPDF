//! Rendering and printing.

use crate::images::RasterFormat;
use crate::layers::Layer;
use crate::names::names;

/// A device color space.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub enum ColorSpace {
    /// CMYK.
    Cmyk,
    /// Grayscale.
    Gray,
    /// RGB.
    #[default]
    Rgb,
}

names!(ColorSpace { Cmyk, Gray, Rgb });

/// How a printer uses both sides of the paper.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub enum Duplex {
    /// Both sides, flipped on the long edge.
    LongEdge,
    /// Both sides, flipped on the short edge.
    ShortEdge,
    /// One side.
    #[default]
    Simplex,
}

names!(Duplex {
    LongEdge,
    ShortEdge,
    Simplex
});

/// Options for [`Page::export_vector`](crate::page::Page::export_vector).
#[derive(Clone, Copy, Debug, Default)]
#[non_exhaustive]
pub struct ExportVectorOptions {
    /// The format to write.
    pub format: VectorFormat,
}

/// Options for [`Document::print`](crate::document::Document::print).
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct PrintOptions {
    /// `None`: 1.
    pub copies: Option<u32>,
    /// Sides of the paper.
    pub duplex: Duplex,
    /// `None`: all pages.
    pub pages: Option<Vec<u32>>,
    /// Empty: the default printer.
    pub printer: String,
    /// How pages fit the paper.
    pub scaling: PrintScaling,
    /// Empty: the printer's default.
    pub tray: String,
}

/// How pages fit the paper.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub enum PrintScaling {
    /// No scaling.
    ActualSize,
    /// Scale to fit.
    #[default]
    Fit,
    /// Shrink pages larger than the paper.
    Shrink,
}

names!(PrintScaling {
    ActualSize,
    Fit,
    Shrink
});

/// Options for [`Page::render`](crate::page::Page::render).
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct RenderOptions {
    /// The color space.
    pub color_space: ColorSpace,
    /// The longer side in pixels, 1 to 65,536; overrides `resolution`. A JPEG side past 65,535
    /// fails `LimitExceeded`.
    pub fit: Option<u32>,
    /// The image format.
    pub format: RasterFormat,
    /// Layers hidden in this rendering, whatever their default.
    pub hidden_layers: Vec<Layer>,
    /// JPEG quality, 1 to 100; `None`: 85.
    pub quality: Option<u8>,
    /// Pixels per inch, 1 to 4800; `None`: 72.
    pub resolution: Option<u32>,
    /// What the rendering is for.
    pub usage: RenderUsage,
}

/// What a rendering is for.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub enum RenderUsage {
    /// On screen.
    #[default]
    Display,
    /// Annotations and optional content as printed.
    Print,
}

names!(RenderUsage { Display, Print });

/// A vector format to export to.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub enum VectorFormat {
    /// PostScript.
    PostScript,
    /// SVG.
    #[default]
    Svg,
}

names!(VectorFormat { PostScript, Svg });
