# Types

The records and enums the working APIs take and return, with what each value does today. The example reads encrypted.pdf's password from the environment variable `PDF_PASSWORD`.

```rust
use std::env;
use std::io::{self, Write as _};

use starlightpdf::document::{Document, OpenOptions};
use starlightpdf::input::{FileSourceOptions, Source};

let mut file = FileSourceOptions::default();
file.file = "encrypted.pdf".into();
let mut options = OpenOptions::default();
options.password = env::var("PDF_PASSWORD")?;
let document = Document::open(&Source::from_file(&file)?, None, &options)?;
let encryption = document.encryption()?;
let cipher = encryption.cipher.name();
let denied: Vec<_> = encryption
    .restrictions
    .iter()
    .map(|permission| permission.name())
    .collect();
writeln!(io::stdout(), "{cipher} {}", denied.join(" "))?; // Aes128 PrintHighQuality
```
```ts
import { readFile } from "node:fs/promises";
import { Document, Source } from "starlightpdf";

const bytes = await readFile("encrypted.pdf");
const password = process.env["PDF_PASSWORD"];
if (password === undefined) throw new Error("PDF_PASSWORD is not set");
await using document = await Document.open(await Source.fromBytes(bytes), null, { password });
const encryption = await document.encryption();
console.log(`${encryption.cipher} ${encryption.restrictions.join(" ")}`); // Aes128 PrintHighQuality
```
```python
import os
import sys

from starlightpdf import Document, Source

source = Source.from_file("encrypted.pdf")
with Document.open(source, password=os.environ["PDF_PASSWORD"]) as document:
    encryption = document.encryption
    cipher, denied = encryption.cipher, encryption.restrictions
    sys.stdout.write(f"{cipher} {' '.join(denied)}\n")  # Aes128 PrintHighQuality
```

How each language represents them:

| Kind            | Rust                                             | JavaScript                            | Python                                                       |
| --------------- | ------------------------------------------------ | ------------------------------------- | ------------------------------------------------------------ |
| Record          | `#[non_exhaustive]` struct with public fields    | plain object with readonly properties | immutable class with read-only properties, compared by value |
| Enum            | `#[non_exhaustive]` enum; `name()` and `FromStr` | string union                          | `Literal` string                                             |
| Optional number | `Option<T>`                                      | `number \| null`                      | `int \| None`                                                |
| Coordinate      | `f64`                                            | `number`                              | `float`                                                      |

Field names are snake_case in Rust and Python, camelCase in JavaScript. Enums and records may gain values and fields in later versions. Option records are listed on each operation's page.

## Align

How [`Page.draw_text`](/docs/features/drawing) aligns lines: `Center`, `End`, `Justify`, `Start` (default). All work; in a right-to-left paragraph `Start` is the right edge.

## Anchor

Where on the page [`Document.stamp`](/docs/features/drawing) puts a stamp: `Bottom`, `BottomLeft`, `BottomRight`, `Center` (default), `Left`, `Right`, `Top`, `TopLeft`, `TopRight`. All work.

## AnnotationInfo

An annotation's properties, from [`Annotation.info`](/docs/features/annotations). Places are points on the [displayed page](/docs/concepts/coordinates), origin top-left.

| Field         | Type                                | Description                                                          |
| ------------- | ----------------------------------- | -------------------------------------------------------------------- |
| `kind`        | [`AnnotationKind`](#annotationkind) | The kind.                                                            |
| `x`           | float                               | Left edge.                                                           |
| `y`           | float                               | Top edge.                                                            |
| `width`       | float                               | Width.                                                               |
| `height`      | float                               | Height.                                                              |
| `quads`       | list of float                       | Eight numbers per quadrilateral, for markup.                         |
| `path`        | string                              | SVG path data of a line, polyline, polygon or ink.                   |
| `line_ending` | [`LineEnding`](#lineending)         | At a line's or polyline's end.                                       |
| `icon`        | string                              | A note's icon.                                                       |
| `popup`       | bool                                | Has a popup.                                                         |
| `target`      | string                              | Where a link goes.                                                   |
| `name`        | string                              | Empty.                                                               |
| `color`       | string                              | A redaction mark's interior colour, else its colour; empty for none. |
| `opacity`     | float                               | 0 to 1.                                                              |
| `author`      | string                              | The author.                                                          |
| `contents`    | string                              | The text.                                                            |
| `modified`    | string                              | When it last changed, ISO 8601; empty for unknown.                   |

## AnnotationKind

An annotation's kind (ISO 32000-2:2020, 12.5.6.1): `Ellipse`, `FileAttachment`, `FreeText`, `Highlight`, `Ink`, `Line`, `Link`, `Media`, `Model3d`, `Note` (default), `Other`, `Polygon`, `Polyline`, `Popup`, `Rectangle`, `Redact`, `RubberStamp`, `Squiggly`, `Strikeout`, `Underline`, `Widget`.

Every kind is read. [`Page.add_annotation`](/docs/features/annotations) adds all but `FileAttachment`, `FreeText`, `Media`, `Model3d` and `RubberStamp`, which fail `NotImplemented`, and `Other`, `Popup` and `Widget`, which are read only.

## BlendMode

How [`Page.draw_path`](/docs/features/drawing) mixes with what is under it (ISO 32000-2:2020, 11.3.5): `Color`, `ColorBurn`, `ColorDodge`, `Darken`, `Difference`, `Exclusion`, `HardLight`, `Hue`, `Lighten`, `Luminosity`, `Multiply`, `Normal` (default), `Overlay`, `Saturation`, `Screen`, `SoftLight`. All work.

## Block

A piece of text and its box, from [`Page.blocks`](/docs/features/text). Places are points on the [displayed page](/docs/concepts/coordinates), origin top-left.

| Field     | Type    | Description                |
| --------- | ------- | -------------------------- |
| `text`    | string  | The text.                  |
| `x`       | float   | Left edge.                 |
| `y`       | float   | Top edge.                  |
| `width`   | float   | Width.                     |
| `height`  | float   | Height.                    |
| `heading` | integer | Heading level, 0 for none. |

## BlockUnit

The unit of [`Page.blocks`](/docs/features/text): `Character`, `Column`, `Line`, `Paragraph` (default), `Word`.

## BookmarkInfo

A bookmark's properties, from [`Bookmark.info`](/docs/features/bookmarks) (ISO 32000-2:2020, 12.3.3).

| Field    | Type   | Description                                                                                                                         |
| -------- | ------ | ----------------------------------------------------------------------------------------------------------------------------------- |
| `title`  | string | The title.                                                                                                                          |
| `target` | string | Where it goes: a URI other than `javascript:`, or `#` and an RFC 8118 fragment such as `#page=3` (pages from 1); empty for nowhere. |
| `open`   | bool   | Children shown.                                                                                                                     |
| `bold`   | bool   | Bold title.                                                                                                                         |
| `italic` | bool   | Italic title.                                                                                                                       |
| `color`  | string | The title's colour; empty for none.                                                                                                 |

## Boundary

A page boundary for [`Page.boundary`](/docs/features/pages) and [`Page.set_boundary`](/docs/features/pages) (ISO 32000-2:2020, 14.11.2): `Art`, `Bleed`, `Crop` (default), `Media`, `Trim`. All work.

## Capability

A part a build can include, from [`capabilities`](/docs/features/library): `Conversion`, `Ocr`, `Printing`, `Rendering`, `Signing`.

Only `Conversion`, `Rendering` and `Signing` exist today; a build reports those it includes, and `Conversion` needs `Rendering`.

## ChangeStatus

What changed after signing, from [`Signature.verify`](/docs/features/signatures): `Allowed`, `Disallowed`, `Unchanged`.

## Cipher

An encryption algorithm: `Aes128`, `Aes256`, `Rc4`, `Unencrypted`.

[`Document.encryption`](/docs/features/encryption) reports every value. In `save`'s `cipher` option, unset keeps the source's encryption, `Unencrypted` removes it and the others [protect with passwords](/docs/features/encryption#protect-with-passwords).

## ColorSpace

A device colour space: `Cmyk`, `Gray`, `Rgb`.

| Used by                                                              | Works         | Fails `NotImplemented` |
| -------------------------------------------------------------------- | ------------- | ---------------------- |
| [`Page.render`](/docs/features/render) `color_space` (default `Rgb`) | `Rgb`, `Gray` | `Cmyk`                 |
| [`Document.save`](/docs/features/save) `color_space` (default unset) | `Gray`        | `Rgb`, `Cmyk`          |

## Deviation

A place where input breaks a standard, from [`Document.warnings`](/docs/concepts/errors).

| Field           | Type             | Description                                             |
| --------------- | ---------------- | ------------------------------------------------------- |
| `clause`        | string           | Standard and clause, such as `ISO 32000-2:2020, 7.5.4`. |
| `message`       | string           | What deviates.                                          |
| `object_number` | optional integer | The object, when known.                                 |
| `offset`        | optional integer | Byte offset in the source, when known.                  |
| `page`          | optional integer | The page index, when known.                             |

## Digest

A digest algorithm, from [`Signature.info`](/docs/features/signatures): `Sha1`, `Sha256`, `Sha384`, `Sha512`. Signing fails `InvalidArgument` for `Sha1`.

## Encryption

How a document is protected, from [`Document.encryption`](/docs/features/encryption).

| Field          | Type                                | Description                                   |
| -------------- | ----------------------------------- | --------------------------------------------- |
| `cipher`       | [`Cipher`](#cipher)                 | The algorithm; `Unencrypted` for none.        |
| `certificate`  | bool                                | Certificate-based rather than password-based. |
| `restrictions` | list of [`Permission`](#permission) | What the user password denies.                |

## ErrorCode

The code of a `PdfError`. See [Error codes](/docs/reference/error-codes).

## FieldInfo

A form field's properties, from `Field.info`. Places are its first widget's, in points on the [displayed page](/docs/concepts/coordinates), origin top-left.

| Field                | Type                      | Description                                                                           |
| -------------------- | ------------------------- | ------------------------------------------------------------------------------------- |
| `kind`               | [`FieldKind`](#fieldkind) | The kind.                                                                             |
| `name`               | string                    | Fully qualified name.                                                                 |
| `value`              | string                    | The value; several selected choices separated by line feeds.                          |
| `choices`            | list of string            | A dropdown's or list's export values; what a checkbox or radio group takes but `Off`. |
| `page`               | optional integer          | The first widget's page; none for no widget.                                          |
| `x`                  | float                     | Left edge.                                                                            |
| `y`                  | float                     | Top edge.                                                                             |
| `width`              | float                     | Width.                                                                                |
| `height`             | float                     | Height.                                                                               |
| `read_only`          | bool                      | Not editable.                                                                         |
| `required`           | bool                      | Must be filled.                                                                       |
| `tooltip`            | string                    | The tooltip.                                                                          |
| `calculation_script` | string                    | JavaScript that computes the value, never run.                                        |
| `format_script`      | string                    | JavaScript that formats the value, never run.                                         |
| `validation_script`  | string                    | JavaScript that checks a new value, never run.                                        |

## FieldKind

A form field's kind (ISO 32000-2:2020, 12.7.4.1): `Button`, `Checkbox`, `Dropdown`, `List`, `Radio`, `Signature`, `Text` (default). All are read.

## FillRule

Which areas a fill of [`Page.draw_path`](/docs/features/drawing) paints (ISO 32000-2:2020, 8.5.3.3): `EvenOdd`, `NonZero` (default). Both work.

## FontInfo

A font's properties, from [`Font.info`](/docs/features/drawing).

| Field       | Type                    | Description                                   |
| ----------- | ----------------------- | --------------------------------------------- |
| `base_font` | string                  | The PostScript name.                          |
| `kind`      | [`FontKind`](#fontkind) | The kind; `Type0` for an added font.          |
| `embedded`  | bool                    | The font is embedded; true for an added font. |
| `subset`    | bool                    | Only the glyphs drawn are embedded.           |

## FontKind

A font's kind (ISO 32000-2:2020, 9.5): `TrueType`, `Type0`, `Type1`, `Type3`. Only `Type0` is given today.

## Hit

A match on one line, from [`Document.search`](/docs/features/text). Places are points on the
[displayed page](/docs/concepts/coordinates), origin top-left.

| Field    | Type    | Description             |
| -------- | ------- | ----------------------- |
| `page`   | integer | The page index.         |
| `text`   | string  | The matched characters. |
| `x`      | float   | Left edge.              |
| `y`      | float   | Top edge.               |
| `width`  | float   | Width.                  |
| `height` | float   | Height.                 |

## ImageFormat

An image file format for [`Page.draw_image`](/docs/features/images)'s `format` option; unset detects it: `Arw`, `Avif`, `Bmp`, `Ccitt`, `Cr2`, `Cr3`, `Dds`, `Dicom`, `Dng`, `Dpx`, `Emf`, `Eps`, `Gif`, `Hdr`, `Heif`, `Ico`, `Jbig2`, `Jpeg`, `Jpeg2000`, `JpegXl`, `Nef`, `OpenExr`, `Orf`, `Pcx`, `Png`, `Pnm`, `Psd`, `Qoi`, `Raf`, `Rw2`, `Svg`, `Tga`, `Tiff`, `WebP`, `Wmf`, `Xbm`, `Xpm`.

Only `Jpeg`, `Png` and `Tiff` work; the others fail `Unsupported`.

## ImageFrame

A frame of an image file, from [`image_frames`](/docs/features/images), sized as `Page.draw_image` draws it by default: turned by the file's orientation.

| Field                   | Type          | Description                                           |
| ----------------------- | ------------- | ----------------------------------------------------- |
| `width`                 | integer       | Width in pixels.                                      |
| `height`                | integer       | Height in pixels.                                     |
| `horizontal_resolution` | float or none | Pixels an inch across; none when the file gives none. |
| `vertical_resolution`   | float or none | Pixels an inch down; none when the file gives none.   |

## ImageFrames

The [cursor](/docs/concepts/api-model) of [`ImageFrame`](#imageframe) records [`image_frames`](/docs/features/images) returns. It also counts them all: `count()` in Rust, `count` in JavaScript, `len()` in Python.

## Imposition

How [`Document.impose`](/docs/features/arrange) puts pages on sheets: `NUp` (default, `columns` × `rows` pages a sheet), `Booklet`, `Poster`, `Tile`. Only `NUp` works; the others fail `NotImplemented`.

## InfoDictionary

The document information dictionary, from [`Document.info_dictionary`](/docs/features/metadata) (ISO 32000-2:2020, 14.3.3). Every field is a string; an absent entry is empty. Dates are ISO 8601, such as `2026-11-17T10:15:00Z`.

| Field      | Description                                |
| ---------- | ------------------------------------------ |
| `title`    | The title.                                 |
| `author`   | The author.                                |
| `subject`  | The subject.                               |
| `keywords` | Keywords.                                  |
| `creator`  | The application that created the original. |
| `producer` | The application that wrote the PDF.        |
| `created`  | Creation date.                             |
| `modified` | Last modification date.                    |

## LineEnding

How a line or polyline [annotation](/docs/features/annotations) ends at its last point (ISO 32000-2:2020, 12.5.6.7): `ClosedArrow`, `OpenArrow`, `Plain` (default). All work.

## Matrix

An affine transform, from [`Page.user_space_matrix`](/docs/features/pages): x' = m11·x + m21·y + dx, y' = m12·x + m22·y + dy.

| Field | Type  | Description             |
| ----- | ----- | ----------------------- |
| `m11` | float | Scale of x into x'.     |
| `m12` | float | Share of x in y'.       |
| `m21` | float | Share of y in x'.       |
| `m22` | float | Scale of y into y'.     |
| `dx`  | float | Horizontal translation. |
| `dy`  | float | Vertical translation.   |

## ObjectId

An indirect object's number and generation, from [`Document.catalog`](/docs/features/objects) and [`Page.id`](/docs/features/pages), and taken by [`Document.object`](/docs/features/objects) and [`Document.stream_data`](/docs/features/objects).

| Field        | Type    | Description            |
| ------------ | ------- | ---------------------- |
| `number`     | integer | The object number.     |
| `generation` | integer | The generation number. |

Rust: `ObjectId::default()`, then set the fields. JavaScript: `{ number, generation }`. Python: `ObjectId(number, generation)`, hashable.

## Optimization

A whole-file optimization in [`Document.save`](/docs/features/save)'s `optimizations` option.

| Value             | Works | Does                                                                                                 |
| ----------------- | ----- | ---------------------------------------------------------------------------------------------------- |
| `CompressStreams` | yes   | Compresses streams with `FlateDecode` where smaller (PDF 1.2 and later).                             |
| `Deduplicate`     | yes   | Stores identical streams, fonts and other shared resources once.                                     |
| `ObjectStreams`   | yes   | Packs objects into object streams behind a cross-reference stream where smaller (PDF 1.5 and later). |
| `SubsetFonts`     | yes   | Removes glyphs no content shows from embedded TrueType and CFF fonts.                                |
| `Linearize`       | no    | Fast web view. Fails `NotImplemented`.                                                               |

## OutputFormat

The format of [`Document.convert_to`](/docs/features/text): `Docx`, `Html`, `Json`, `Markdown`, `Text` (default), `Xlsx`, `Xml`. `Text`, `Markdown` and `Html` work; the others fail `NotImplemented`.

## Permission

A user permission (ISO 32000-2:2020, 7.6.4.2): `Annotate`, `Assemble`, `Copy`, `Edit`, `FillForms`, `Print`, `PrintHighQuality`. Reported in [`Encryption`](#encryption)'s `restrictions`, denied by `save`'s `restrictions`.

## RasterFormat

The image format of [`Page.render`](/docs/features/render): `Heif`, `Jpeg`, `Png` (default), `Tiff`. `Png` and `Jpeg` work; `Tiff` and `Heif` fail `NotImplemented`.

## Rect

A rectangle in default user space, y up, from [`Page.boundary`](/docs/features/pages). See [Coordinates and units](/docs/concepts/coordinates#boundaries).

| Field    | Type  | Description  |
| -------- | ----- | ------------ |
| `x`      | float | Left edge.   |
| `y`      | float | Bottom edge. |
| `width`  | float | Width.       |
| `height` | float | Height.      |

## RenderUsage

What a [render](/docs/features/render) is for: `Display` (default, on screen) or `Print` (annotations and optional content as printed). Both work.

## Revocation

A certificate's revocation status, from [`Signature.verify`](/docs/features/signatures): `Good`, `Revoked`, `Unknown`. Always `Unknown` today.

## SaveMode

How [`Document.save`](/docs/features/save) writes: `Rewrite` (default), `Incremental`, `InPlace`. `Incremental` fails `IncrementalRefused` where the source's bytes cannot be kept; `InPlace` fails `NotImplemented`, or `IncrementalRefused` after redactions.

## SaveReport

What [`Document.save`](/docs/features/save) did.

| Field               | Type           | Description                                                                                 |
| ------------------- | -------------- | ------------------------------------------------------------------------------------------- |
| `length`            | integer        | Bytes written.                                                                              |
| `broken_signatures` | list of string | Names of the signature fields the save invalidated; non-empty only with `break_signatures`. |

## SignatureInfo

A signature's properties, from [`Signature.info`](/docs/features/signatures) (ISO 32000-2:2020, 12.8.1). Absent entries are empty; dates are ISO 8601.

| Field            | Type                              | Description                                                         |
| ---------------- | --------------------------------- | ------------------------------------------------------------------- |
| `field`          | string                            | The signature field's full name.                                    |
| `kind`           | [`SignatureKind`](#signaturekind) | The kind.                                                           |
| `signer`         | string                            | The signer certificate's subject (RFC 4514).                        |
| `certificates`   | bytes                             | The certificates in the signature, DER, concatenated, signer first. |
| `digest`         | [`Digest`](#digest)               | The digest algorithm.                                               |
| `reason`         | string                            | Why it was signed.                                                  |
| `location`       | string                            | Where it was signed.                                                |
| `contact`        | string                            | The signer's contact information.                                   |
| `signing_time`   | string                            | When it was signed, by the signature dictionary.                    |
| `timestamp_time` | string                            | The timestamp token's date; always empty today.                     |

`Contents` that holds no CMS gives an empty `signer`, no certificates and `Sha256`.

## SignatureKind

A signature's kind (ISO 32000-2:2020, 12.8.2.2, 12.8.5): `Approval`, `Certification` (no changes allowed), `CertificationForms` (form filling allowed), `CertificationAnnotations` (form filling and annotations allowed), `DocumentTimestamp`.

## Size

A page's size as displayed, in points, from [`Page.size`](/docs/features/pages).

| Field    | Type  | Description |
| -------- | ----- | ----------- |
| `width`  | float | Width.      |
| `height` | float | Height.     |

## SplitBy

Where [`Document.split`](/docs/features/arrange) starts parts: `Pages` (default, every `count` pages), `Ranges` (at each of `starts`), `Bookmarks`, `Size`. `Pages` and `Ranges` work; `Bookmarks` and `Size` fail `NotImplemented`.

## Standard

A standard a saved document conforms to, for [`Document.save`](/docs/features/save)'s `standards` option: `FacturX`, `Pdf`, `PdfA1A`, `PdfA1B`, `PdfA2A`, `PdfA2B`, `PdfA2U`, `PdfA3A`, `PdfA3B`, `PdfA3U`, `PdfA4`, `PdfA4E`, `PdfA4F`, `PdfE1`, `PdfUa1`, `PdfUa2`, `PdfVt`, `PdfX1A`, `PdfX3`, `PdfX4`, `PdfX6`.

None works yet: any non-empty `standards` fails `NotImplemented`.

## TextSpan

A piece of a line in one font, size, color and opacity, from [`Page.text`](/docs/features/text). Places are points on
the [displayed page](/docs/concepts/coordinates), origin top-left.

| Field       | Type   | Description                                                            |
| ----------- | ------ | ---------------------------------------------------------------------- |
| `text`      | string | The text.                                                              |
| `font`      | string | The font's `BaseFont`; empty for a Type 3 font.                        |
| `font_size` | float  | Size as displayed.                                                     |
| `color`     | string | As `draw_text` takes it: `device-cmyk()` or `#rrggbb`; empty for none. |
| `opacity`   | float  | 0 to 1.                                                                |
| `layer`     | layer  | Always none: layers are not read yet.                                  |
| `x`         | float  | Left edge.                                                             |
| `y`         | float  | Top edge.                                                              |
| `width`     | float  | Width.                                                                 |
| `height`    | float  | Height.                                                                |

## TextDirection

The direction of each paragraph [`Page.draw_text`](/docs/features/drawing) draws: `Auto` (default), `LeftToRight`, `RightToLeft`, `Vertical`.

`Auto` is that of the paragraph's first strong character, else left to right. `Vertical` fails `NotImplemented`.

## Verification

What [`Signature.verify`](/docs/features/signatures) found.

| Field        | Type                            | Description                                   |
| ------------ | ------------------------------- | --------------------------------------------- |
| `intact`     | bool                            | The signed bytes are unchanged.               |
| `trusted`    | bool                            | The certificate chain reaches one of `roots`. |
| `changes`    | [`ChangeStatus`](#changestatus) | What changed after signing.                   |
| `revocation` | [`Revocation`](#revocation)     | The signer certificate's revocation status.   |

## Version

A PDF version, from [`Document.version`](/docs/concepts/documents) and [`header_version`](/docs/features/library), and taken by [`Document.create`](/docs/features/create) (default 2.0).

| Rust                                                                                     | JavaScript       | Python           |
| ---------------------------------------------------------------------------------------- | ---------------- | ---------------- |
| `Version { major: u8, minor: u8 }`; build with `Version::default()`, then set the fields | `[major, minor]` | `(major, minor)` |
