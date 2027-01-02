//! Pages of created, changed, split and joined documents, read before saving, and the source
//! bytes inserting and splitting read.

extern crate alloc;

#[path = "support/pdf.rs"]
pub mod pdf;

use alloc::sync::Arc;
use core::error::Error;
use core::ops::Range;
use core::sync::atomic::{AtomicUsize, Ordering};
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};
use std::{fs, io};

use starlightpdf::arrange::{
    ImposeOptions, InsertBlankPageOptions, InsertPagesOptions, SplitBy, SplitOptions,
};
use starlightpdf::document::{
    CloseOptions, CreateOptions, Document, OpenOptions, Optimization, PageOptions, SaveOptions,
};
use starlightpdf::drawing::{DrawImageOptions, DrawPathOptions};
use starlightpdf::input::{
    BytesSourceOptions, FileSourceOptions, ReadAt, ReadAtSourceOptions, Source,
};
use starlightpdf::limits::{ResourcePolicy, ResourcePolicyOptions};
use starlightpdf::objects::{ObjectId, ObjectOptions, StreamDataOptions};
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf::page::{Boundary, BoundaryOptions, Page, SetRotationOptions};
use starlightpdf::progress::Progress;
#[cfg(feature = "rendering")]
use starlightpdf::rendering::RenderOptions;
use starlightpdf::security::Cipher;
use starlightpdf::{ErrorCode, PdfError};

/// The corpus directory.
const CORPUS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../tests/corpus");

/// Content drawing image `ImA` (ISO 32000-2:2020, 8.8).
const DRAWS_A: &[u8] = b"q 10 0 0 10 0 0 cm /ImA Do Q";

/// Content drawing image `ImB`.
const DRAWS_B: &[u8] = b"q 10 0 0 10 0 0 cm /ImB Do Q";

/// Resources naming [`source`]'s images.
const IMAGES: &str = "<< /XObject << /ImA 4 0 R /ImB 5 0 R >> >>";

/// Links of [`Counted::named`], one per destination name.
const LINKS: usize = 1_024;

/// Pages of [`Counted::flat`].
const PAGES: usize = 4_096;

/// The crop boxes and rotations of split/pages.pdf's pages.
///
/// ISO 32000-2:2020, 7.7.3.4: the root gives `MediaBox` 0 0 612 792 and `Rotate` 90, the node
/// over pages 1 and 2 `CropBox` 10 10 600 780 and `Rotate` 180.
const SOURCE_PAGES: [&str; 5] = [
    "0 0 612 792 90",
    "10 10 590 770 180",
    "20 20 280 380 270",
    "0 0 420 595 0",
    "50 50 450 650 90",
];

/// Image `ImB` of [`source`].
const UNUSED: &[u8] = b"SECRETBBB";

/// Image `ImA` of [`source`], 3 × 3 grey samples.
const USED: &[u8] = b"PUBLICAAA";

/// A PDF that counts the bytes it serves, in all and from objects it watches.
struct Counted {
    /// The file.
    bytes: Vec<u8>,
    /// Bytes served.
    served: AtomicUsize,
    /// The watched objects' bytes.
    watched: Range<usize>,
    /// Bytes served from the watched objects.
    watched_served: AtomicUsize,
}

impl Counted {
    /// The file of [`PAGES`] pages, all kids of the root page tree node, which gives them a direct
    /// `Resources`: catalog 1, root 2, pages from 3; the root watched
    /// (ISO 32000-2:2020, 7.5, 7.7.3).
    fn flat() -> Self {
        let kids: Vec<String> = (3..PAGES + 3).map(|kid| format!("{kid} 0 R")).collect();
        let mut objects = vec![
            String::from("<< /Type /Catalog /Pages 2 0 R >>"),
            format!(
                "<< /Type /Pages /MediaBox [0 0 612 792] /Resources << /ProcSet [/PDF] >> /Count {PAGES} /Kids [{}] >>",
                kids.join(" ")
            ),
        ];
        objects.resize(PAGES + 2, String::from("<< /Type /Page /Parent 2 0 R >>"));
        Self::new(&objects, 2..3)
    }

    /// A page with [`LINKS`] links, link `at` to it by name `order(at)` of the destinations name
    /// tree, given by `naming`, whose root holds leaves of `leaf` names each: catalog 1, root page
    /// tree node 2, page 3, the name tree from 4, watched (ISO 32000-2:2020, 7.9.6, 12.3.2.4,
    /// 12.5.6.5).
    fn named(leaf: usize, order: Order, naming: Naming) -> Self {
        let name = |at: usize| format!("(d{at:05})");
        let links: Vec<String> = (0..LINKS)
            .map(|at| {
                format!(
                    "<< /Type /Annot /Subtype /Link /Rect [0 0 9 9] {} >>",
                    naming(&name(order(at)))
                )
            })
            .collect();
        let leaves = LINKS.div_ceil(leaf);
        let kids: Vec<String> = (5..leaves.saturating_add(5))
            .map(|kid| format!("{kid} 0 R"))
            .collect();
        let mut objects = vec![
            String::from("<< /Type /Catalog /Pages 2 0 R /Names << /Dests 4 0 R >> >>"),
            String::from("<< /Type /Pages /MediaBox [0 0 612 792] /Count 1 /Kids [3 0 R] >>"),
            format!(
                "<< /Type /Page /Parent 2 0 R /Annots [{}] >>",
                links.join(" ")
            ),
            format!("<< /Kids [{}] >>", kids.join(" ")),
        ];
        for index in 0..leaves {
            let first = index.saturating_mul(leaf);
            let last = first.saturating_add(leaf).min(LINKS).saturating_sub(1);
            let names: Vec<String> = (first..=last)
                .map(|at| format!("{} [3 0 R /Fit]", name(at)))
                .collect();
            objects.push(format!(
                "<< /Limits [{} {}] /Names [{}] >>",
                name(first),
                name(last),
                names.join(" ")
            ));
        }
        let end = objects.len().saturating_add(1);
        Self::new(&objects, 4..end)
    }

    /// A file of numbered `objects`, from 1, watching objects `watched` (ISO 32000-2:2020, 7.5).
    fn new(objects: &[String], watched: Range<usize>) -> Self {
        let (bytes, offsets) = pdf::laid("2.0", "\r\n", objects);
        // Object n spans offsets n - 1 to n.
        let at = |number: usize| {
            number
                .checked_sub(1)
                .and_then(|index| offsets.get(index))
                .copied()
                .unwrap_or_default()
        };
        let range = at(watched.start)..at(watched.end);
        Self {
            bytes,
            served: AtomicUsize::new(0),
            watched: range,
            watched_served: AtomicUsize::new(0),
        }
    }
}

impl ReadAt for Counted {
    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> io::Result<usize> {
        let start = usize::try_from(offset).unwrap_or(usize::MAX);
        let rest = self.bytes.get(start..).unwrap_or_default();
        let count = rest.len().min(buffer.len());
        for (to, from) in buffer.iter_mut().zip(rest) {
            *to = *from;
        }
        let end = start.saturating_add(count);
        let overlap = end
            .min(self.watched.end)
            .saturating_sub(start.max(self.watched.start));
        let _watched = self.watched_served.fetch_add(overlap, Ordering::Relaxed);
        let _all = self.served.fetch_add(count, Ordering::Relaxed);
        Ok(count)
    }

    fn size(&self) -> io::Result<u64> {
        u64::try_from(self.bytes.len()).map_err(|_error| io::ErrorKind::InvalidData.into())
    }
}

/// The entries by which a link of [`Counted::named`] names its destination, given the name.
type Naming = fn(&str) -> String;

/// The name link `at` of [`Counted::named`] uses, by its index.
type Order = fn(usize) -> usize;

/// A progress callback that keeps what each call tells and never cancels.
#[derive(Default)]
struct Told {
    /// Each call's done and total, in order.
    calls: Mutex<Vec<(u64, u64)>>,
}

impl Progress for Told {
    fn update(&self, done: u64, total: u64) -> bool {
        self.calls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((done, total));
        true
    }
}

/// A document holding pages inserted from another inserts into itself, those pages included
/// (ISO 32000-2:2020, 7.7.3.2, 7.7.3.4).
///
/// # Errors
///
/// If a call fails or a page's box or rotation differs.
#[test]
fn a_document_with_inserted_pages_inserts_into_itself() -> Result<(), Box<dyn Error>> {
    let target = corpus("insert/target.pdf")?;
    target.insert_pages(
        &corpus("insert/inherited.pdf")?,
        &InsertPagesOptions::default(),
    )?;
    target.insert_pages(&target, &InsertPagesOptions::default())?;
    // The target's pages, 100 × 50 cropped and rotated 270 by its root, then the source's.
    let once = [
        "0 0 100 50 270",
        "0 0 100 50 270",
        "0 0 200 300 0",
        "10 20 180 260 90",
        "10 20 180 260 180",
    ];
    same(&every(&saved(&target)?)?, &[once, once].concat())?;
    Ok(())
}

/// A page tree kid that is a free object, so null, is skipped after an edit as before it: the
/// page and the blank page inserted, and no page 2 (ISO 32000-2:2020, 7.3.10, 7.7.3.2).
///
/// # Errors
///
/// If a call fails, the count is not 2 or page 2 is not `InvalidArgument`.
#[test]
fn a_free_kid_is_skipped_after_an_edit() -> Result<(), Box<dyn Error>> {
    let document = corpus("pages/kid-missing.pdf")?;
    drop(document.insert_blank_page(&InsertBlankPageOptions::default())?);
    let count = document.page_count()?;
    let mut options = PageOptions::default();
    options.index = 2;
    let code = document.page(&options).err().map(|error| error.code());
    if (count, code) != (2, Some(ErrorCode::InvalidArgument)) {
        return Err(format!("{count} pages, page 2 {code:?}").into());
    }
    Ok(())
}

/// A link's `GoTo` action to another part behind a reference to a reference, its `S` too, is
/// refused as when direct (ISO 32000-2:2020, 7.3.10, 12.6.4.2).
///
/// # Errors
///
/// If a call fails or the split is not refused with `LossRefused`.
#[test]
fn a_link_behind_references_is_refused() -> Result<(), Box<dyn Error>> {
    let code = corpus("split/link-behind-references.pdf")?
        .split(&by_pages(1))
        .and_then(|parts| parts.next())
        .err()
        .map(|error| error.code());
    if code != Some(ErrorCode::LossRefused) {
        return Err(format!("{code:?}, not LossRefused").into());
    }
    Ok(())
}

/// A blank page inserted before page 10 of a node holding 64 pages is page 10, the others in
/// order (ISO 32000-2:2020, 7.7.3.2).
///
/// # Errors
///
/// If a call fails or a page is out of order.
#[test]
fn a_page_inserted_into_a_full_node_keeps_its_index() -> Result<(), Box<dyn Error>> {
    let document = one_page()?;
    let mut ids = vec![document.page(&PageOptions::default())?.id()?];
    for _ in 0_u8..63 {
        ids.push(
            document
                .insert_blank_page(&InsertBlankPageOptions::default())?
                .id()?,
        );
    }
    let inserted = document.insert_blank_page(&blank(200.0, 100.0, Some(10)))?;
    ids.insert(10, inserted.id()?);
    for (index, &expected) in (0_u32..).zip(&ids) {
        let mut options = PageOptions::default();
        options.index = index;
        if document.page(&options)?.id()? != expected {
            return Err(format!("page {index} is out of order").into());
        }
    }
    Ok(())
}

/// An inserted page's annotation that refers to a page and a page tree node not inserted, not
/// as a link, refers to null in their place (ISO 32000-2:2020, 7.3.10, 7.7.3.2).
///
/// # Errors
///
/// If a call fails or the annotation refers to either.
#[test]
fn a_page_not_inserted_stays_out() -> Result<(), Box<dyn Error>> {
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /MediaBox [0 0 612 792] /Count 2 /Kids [3 0 R 5 0 R] >>",
        "<< /Type /Page /Parent 2 0 R /Annots [4 0 R] >>",
        "<< /Type /Annot /Subtype /Text /Rect [0 0 9 9] /Other [5 0 R 2 0 R] >>",
        "<< /Type /Page /Parent 2 0 R >>",
    ]
    .map(String::from);
    let source = open_counted(&Arc::new(Counted::new(&objects, 0..0)))?;
    let target = Document::create(None, &CreateOptions::default())?;
    let mut options = InsertPagesOptions::default();
    options.pages = Some(vec![0]);
    target.insert_pages(&source, &options)?;
    let note = referred(&first_page(&target)?, "/Annots")?;
    let written = text(&target, note)?;
    if !written.contains("/Other [null null]") {
        return Err(format!("the note refers elsewhere: {written}").into());
    }
    Ok(())
}

/// Of a part's pages inheriting `ImA` and `ImB`, one drawing `ImA` keeps it alone, one whose
/// content cannot be read keeps both.
///
/// That content has an unknown filter, or an inline image whose data a render may end elsewhere
/// than this library can tell: a width real or past 2^31, a string, 1,100 numbers, a colour
/// space resource, a device colour space with a default in scope, operands before `BI` or `BI`
/// in an array, after which a render passes over the operation (ISO 32000-2:2020, 7.4,
/// 7.7.3.4, 7.8.2, 7.8.3, 8.6.5.6, 8.9.7).
///
/// Content streams are read as one: `ImB` is left out where they end between operations or an
/// image runs on into the next (7.8.2).
///
/// # Errors
///
/// If a call fails or a page names other images.
#[test]
fn a_page_with_unreadable_content_keeps_its_resources_whole() -> Result<(), Box<dyn Error>> {
    let unreadable = pdf::stream("/Filter /NoSuchFilter", b"q Q");
    let inline = |entries: &str| {
        let data = b"zzzzzzzzzzzzzzzzzzzz\nEI\n";
        pdf::stream(
            "",
            &[format!("BI {entries} ID\n").as_bytes(), data, DRAWS_A].concat(),
        )
    };
    // Counted, the data ends after `Do`; scanned, at the first `EI`.
    let after = |before: &str, image: &str| {
        pdf::stream(
            "",
            &[before.as_bytes(), image.as_bytes(), DRAWS_A, b"\nEI\n"].concat(),
        )
    };
    let counted = "BI /W 33 /H 1 /CS /G /BPC 8 ID\nx ] EI\n";
    let many = format!("/W 160 /H 1 /IM true /D [{}]", "0 ".repeat(1_100));
    let defaulted = "<< /XObject << /ImA 4 0 R /ImB 5 0 R >> /ColorSpace << /DefaultGray \
                     [/CalGray << /WhitePoint [0.9505 1 1.089] >>] >> >>";
    let cases = [
        (IMAGES, unreadable),
        (IMAGES, inline("/W 160.0 /H 1 /IM true")),
        (IMAGES, inline("/W 2147483808 /H 1 /IM true")),
        (IMAGES, inline("/W 160 /H 1 /IM true /Note (x)")),
        (IMAGES, inline(&many)),
        (IMAGES, inline("/W 20 /H 1 /CS /CS0 /BPC 8")),
        (defaulted, inline("/W 20 /H 1 /CS /G /BPC 8")),
        (IMAGES, after("<< 1 2 >> ", counted)),
        (IMAGES, after("<< 1 2 >> true ", counted)),
        (
            IMAGES,
            after(&format!("({0}) ({0}) ", "z".repeat(600 * 1024)), counted),
        ),
        (IMAGES, after("[ q ", counted)),
        (
            IMAGES,
            after("[ ", "BI /W 1 /H 1 /CS /G /BPC 8 /F /AHx ID\n] "),
        ),
    ];
    // Of the case labelled `at`, the images of the part's second page.
    let second = |at: &str, content: Vec<u8>, extra: &[Vec<u8>], resources: &str| {
        let pages = [
            ("", pdf::stream("", DRAWS_A)),
            ("", content),
            ("", pdf::stream("", DRAWS_B)),
        ];
        let part = source(true, resources, &pages, extra)?
            .split(&by_pages(2))?
            .next()?
            .ok_or("no part")?;
        let mut found = Vec::new();
        for index in 0..2 {
            let mut options = PageOptions::default();
            options.index = index;
            let page = text(&part, part.page(&options)?.id()?)?;
            found.push(images(&part, &page).map_err(|error| format!("{at}: {error}"))?);
        }
        if found.first() != Some(&vec!["/ImA"]) {
            return Err(format!("{at}: {found:?}").into());
        }
        Ok::<_, Box<dyn Error>>(found.pop().unwrap_or_default())
    };
    for (at, (resources, content)) in cases.into_iter().enumerate() {
        let found = second(&format!("case {at}"), content, &[], resources)?;
        if found != ["/ImA", "/ImB"] {
            return Err(format!("case {at}: {found:?}").into());
        }
    }
    let drawn = [
        &b"BI /W 33 /H 1 /CS /G /BPC 8 ID\nx EI\n"[..],
        DRAWS_A,
        b"\nEI\n",
    ]
    .concat();
    let twice = [drawn.as_slice(), b"<< 1 2 >>"].concat();
    // Whether cut: no `BI` follows operands.
    let joined = [
        ("[6 0 R 7 0 R 8 0 R]", vec![&b"q"[..], DRAWS_A, b"Q"], true),
        ("[6 0 R 7 0 R]", vec![b"<< 1 2 >>", &drawn], false),
        (
            "[6 0 R 7 0 R]",
            vec![b"BI /W 2 /H 1 /CS /G /BPC 8 ID\nx", &drawn],
            true,
        ),
        (
            "[6 0 R 7 0 R]",
            vec![b"BI /W 1 /H 1 /CS /G /BPC 8 /F /AHx ID\n00", &drawn],
            true,
        ),
        ("[6 0 R 6 0 R]", vec![&twice], false),
    ];
    for (at, (listed, streams, cut)) in joined.into_iter().enumerate() {
        let extra: Vec<Vec<u8>> = streams.iter().map(|data| pdf::stream("", data)).collect();
        let label = format!("joined case {at}");
        let found = second(&label, listed.as_bytes().to_vec(), &extra, IMAGES)?;
        if !found.contains(&"/ImA") || cut && found != ["/ImA"] {
            return Err(format!("{label}: {found:?}").into());
        }
    }
    Ok(())
}

/// A part allowed to lose holds no annotation of a page left behind, before or after its own.
///
/// Nor does it hold what only that annotation refers to; its own annotations that named it by
/// `IRT` or `Popup` keep neither those keys nor `RT` (ISO 32000-2:2020, 12.5.6.2, 12.5.6.14).
///
/// # Errors
///
/// If a call fails or a saved part holds the wrong text.
#[test]
fn a_part_holds_no_annotation_of_a_page_left_behind() -> Result<(), Box<dyn Error>> {
    let mut options = by_pages(1);
    options.allow_loss = true;
    let part = notes(true, true, 0)?
        .split(&options)?
        .next()?
        .ok_or("no part")?;
    lost(&part)?;
    // Page 2 first, so that the part of page 1 comes after the annotations it names.
    let back = Document::create(None, &CreateOptions::default())?;
    let mut both = InsertPagesOptions::default();
    both.pages = Some(vec![1, 0]);
    back.insert_pages(&notes(true, true, 0)?, &both)?;
    let parts = back.split(&options)?;
    let _first = parts.next()?;
    lost(&parts.next()?.ok_or("no second part")?)
}

/// A part's annotations whose `IRT` and `Popup` name annotations of another of its pages are not
/// refused and name their copies (ISO 32000-2:2020, 12.5.6.2, 12.5.6.14).
///
/// # Errors
///
/// If a call fails or a reference names another object.
#[test]
fn a_part_keeps_replies_and_popups_among_its_pages() -> Result<(), Box<dyn Error>> {
    let part = notes(true, true, 1)?
        .split(&by_pages(2))?
        .next()?
        .ok_or("no part")?;
    replied(&part, 0)
}

/// A part keeps an image its page draws only through nested content, not one only a page left
/// behind draws.
///
/// The nesting is a form, a tiling pattern, a Type 3 glyph, an annotation's appearance or the
/// soft mask of a shading pattern's graphics state, none with resources of its own; a form or
/// Type 3 font with resources of its own names those, the font kept whole beside `ProcSet`
/// (ISO 32000-2:2020, 7.8.3, 8.7.3, 8.7.4.3, 8.10, 9.6.4, 11.6.5.2, 12.5.5, 14.2).
///
/// # Errors
///
/// If a call fails, a saved part holds the wrong image or its page lacks `ProcSet`.
#[test]
fn a_part_keeps_resources_used_through_nested_content() -> Result<(), Box<dyn Error>> {
    let form = "/Type /XObject /Subtype /Form /BBox [0 0 10 10]";
    let glyph = pdf::stream("", b"10 0 d0 /ImA Do");
    let type3 = "<< /Type /Font /Subtype /Type3 /FontBBox [0 0 10 10] /FontMatrix [1 0 0 1 0 0] \
                 /CharProcs << /g 7 0 R >> /Encoding << /Differences [65 /g] >> /FirstChar 65 \
                 /LastChar 65 /Widths [10]";
    let cases = [
        (
            "<< /XObject << /ImA 4 0 R /ImB 5 0 R /Fm 6 0 R >> >>",
            "",
            &b"/Fm Do"[..],
            pdf::stream(form, DRAWS_A),
            glyph.clone(),
        ),
        (
            "<< /XObject << /ImA 4 0 R /ImB 5 0 R >> /Pattern << /P 6 0 R >> >>",
            "",
            b"/Pattern cs /P scn 0 0 10 10 re f",
            pdf::stream(
                "/Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 10 10] \
                 /XStep 10 /YStep 10",
                DRAWS_A,
            ),
            glyph.clone(),
        ),
        (
            "<< /XObject << /ImA 4 0 R /ImB 5 0 R >> /Font << /F 6 0 R >> >>",
            "",
            b"BT /F 1 Tf (A) Tj ET",
            format!("{type3} >>").into_bytes(),
            glyph.clone(),
        ),
        (
            "<< /ProcSet [/PDF /ImageB] /Font << /F 6 0 R >> /XObject << /ImB 5 0 R >> >>",
            "",
            b"BT /F 1 Tf (A) Tj ET",
            format!("{type3} /Resources << /XObject << /ImB 4 0 R >> >> >>").into_bytes(),
            pdf::stream("", b"10 0 d0 /ImB Do"),
        ),
        (
            IMAGES,
            "/Annots [<< /Type /Annot /Subtype /Square /Rect [0 0 10 10] /AP << /N 6 0 R >> >>]",
            b"q Q",
            pdf::stream(form, DRAWS_A),
            glyph.clone(),
        ),
        (
            "<< /XObject << /ImA 4 0 R /ImB 5 0 R /Fm 6 0 R >> >>",
            "",
            b"/Fm Do",
            pdf::stream(
                &format!("{form} /Resources << /XObject << /ImB 4 0 R >> >>"),
                DRAWS_B,
            ),
            glyph,
        ),
        (
            "<< /XObject << /ImA 4 0 R /ImB 5 0 R >> /Pattern << /P 6 0 R >> >>",
            "",
            b"/Pattern cs /P scn 0 0 10 10 re f",
            b"<< /Type /Pattern /PatternType 2 /Shading << /ShadingType 2 /ColorSpace /DeviceGray \
              /Coords [0 0 10 0] /Function << /FunctionType 2 /Domain [0 1] /N 1 >> >> \
              /ExtGState << /SMask << /Type /Mask /S /Luminosity /G 7 0 R >> >> >>"
                .to_vec(),
            pdf::stream(
                &format!("{form} /Group << /S /Transparency /CS /DeviceGray >>"),
                DRAWS_A,
            ),
        ),
    ];
    for (at, (resources, entries, content, sixth, seventh)) in cases.into_iter().enumerate() {
        let pages = [
            (entries, pdf::stream("", content)),
            ("", pdf::stream("", DRAWS_B)),
        ];
        let extra = [sixth, seventh];
        let part = source(true, resources, &pages, &extra)?
            .split(&by_pages(1))?
            .next()?
            .ok_or("no part")?;
        kept(&part).map_err(|error| format!("case {at}: {error}"))?;
        let page = text(&part, part.page(&PageOptions::default())?.id()?)?;
        if resources.contains("/ProcSet") && !page.contains("/ProcSet [/PDF /ImageB]") {
            return Err(format!("case {at}: {page}").into());
        }
    }
    Ok(())
}

/// A part keeps an image its page draws after a dash pattern and an inline image whose data holds
/// ` EI (`, not one only a page left behind draws.
///
/// Unfiltered, without `L`, the data is 20 grey, 7 RGB or 5 CMYK samples of 8 bits, or 160 bits
/// of a stencil mask: 20 or 21 bytes, then `EI`; the `%` after it starts a comment
/// (ISO 32000-2:2020, 7.2.4, 8.4.3.6, 8.6.4, 8.9.6.2, 8.9.7).
///
/// # Errors
///
/// If a call fails or a saved part holds the wrong image.
#[test]
fn a_part_keeps_what_content_names_after_an_inline_image() -> Result<(), Box<dyn Error>> {
    for entries in [
        "/W 20 /H 1 /CS /G /BPC 8",
        "/W 7 /H 1 /CS /RGB /BPC 8",
        "/W 5 /H 1 /CS /CMYK /BPC 8",
        "/W 160 /H 1 /IM true /I false /DP null",
    ] {
        let content = [
            format!("[ ] 0 d BI {entries} ID\na EI (zzzzzzzzzzzzzz\nEI\n").as_bytes(),
            DRAWS_A,
            b"\n% )\n",
        ]
        .concat();
        let pages = [
            ("", pdf::stream("", &content)),
            ("", pdf::stream("", DRAWS_B)),
        ];
        let part = source(true, IMAGES, &pages, &[])?
            .split(&by_pages(1))?
            .next()?
            .ok_or("no part")?;
        kept(&part).map_err(|error| format!("{entries}: {error}"))?;
    }
    Ok(())
}

/// A part's page inheriting the root's resources keeps only those its content uses
/// (ISO 32000-2:2020, 7.7.3.4, 7.8.3).
///
/// # Errors
///
/// If a call fails or the saved part holds the wrong image.
#[test]
fn a_part_leaves_out_inherited_resources_only_other_pages_use() -> Result<(), Box<dyn Error>> {
    kept(&two(true)?.split(&by_pages(1))?.next()?.ok_or("no part")?)
}

/// A part's page sharing one indirect resource dictionary with a page left behind keeps only
/// what its content uses (ISO 32000-2:2020, 7.8.3).
///
/// # Errors
///
/// If a call fails or the saved part holds the wrong image.
#[test]
fn a_part_leaves_out_shared_resources_only_other_pages_use() -> Result<(), Box<dyn Error>> {
    kept(&two(false)?.split(&by_pages(1))?.next()?.ok_or("no part")?)
}

/// A part whose fields do not fit the memory budget is refused, as the split was before it kept
/// them; allowed, it fails of the budget.
///
/// # Errors
///
/// If a call fails or an answer is another.
#[test]
fn a_part_without_memory_for_its_fields_is_refused() -> Result<(), Box<dyn Error>> {
    let mut file = FileSourceOptions::default();
    file.file = PathBuf::from(format!("{CORPUS}/forms/carry-source.pdf"));
    let source = Source::from_file(&file)?;
    let first = |budget: u64, allow_loss: bool| {
        let mut limits = ResourcePolicyOptions::default();
        limits.memory_budget = Some(budget);
        let policy = ResourcePolicy::new(&limits)?;
        let mut options = by_pages(1);
        options.allow_loss = allow_loss;
        let parts =
            Document::open(&source, Some(&policy), &OpenOptions::default())?.split(&options)?;
        Ok::<_, PdfError>(parts.next().err().map(|error| error.code()))
    };
    let mut refused = 0_usize;
    for budget in (256..8192).step_by(256) {
        if let Ok(Some(allowed)) = first(budget, true) {
            let code = first(budget, false)?;
            if allowed != ErrorCode::BudgetExceeded || code != Some(ErrorCode::LossRefused) {
                return Err(format!("{budget}: {code:?}, allowed {allowed:?}").into());
            }
            refused = refused.saturating_add(1);
        }
    }
    if refused == 0 {
        return Err("no budget for the split alone".into());
    }
    Ok(())
}

/// A part's page an image is drawn on keeps its boundaries and rotation, before saving and after
/// (ISO 32000-2:2020, 7.7.3.4, 8.9.5).
///
/// # Errors
///
/// If a call fails or a page's box or rotation differs.
#[test]
fn a_parts_drawn_page_keeps_its_attributes() -> Result<(), Box<dyn Error>> {
    // The first page inherits all but a crop box, which no node gives.
    let part = corpus("split/pages.pdf")?
        .split(&by_pages(2))?
        .next()?
        .ok_or("no part")?;
    let mut image = BytesSourceOptions::default();
    image.bytes = Arc::new(fs::read(format!("{CORPUS}/images/baseline-rgb.jpg"))?);
    part.page(&PageOptions::default())?.draw_image(
        &Source::from_bytes(&image)?,
        None,
        None,
        &DrawImageOptions::default(),
    )?;
    let expected = SOURCE_PAGES.get(..2).unwrap_or_default();
    same(&every(&part)?, expected)?;
    same(&every(&saved(&part)?)?, expected)?;
    Ok(())
}

/// `object` gives a part's page the resources its saved part holds: the image it draws, not the
/// one a page left behind draws (ISO 32000-2:2020, 7.7.3.4, 7.8.3).
///
/// A page tree node's damaged indirect `Resources` does not fail its object; one without
/// `Resources` gives null, not its parent's.
///
/// # Errors
///
/// If a call fails, a node gives other than null or the page names other images.
#[test]
fn a_parts_object_gives_the_resources_it_saves() -> Result<(), Box<dyn Error>> {
    let page = [("", pdf::stream("", b""))];
    let damaged = source(true, "6 0 R", &page, &[b"<< /A".to_vec()])?;
    let node = text(
        &damaged.split(&by_pages(1))?.next()?.ok_or("no part")?,
        id(2),
    )?;
    // Node 4 has no `Resources`; its parent 2 does.
    let nested = corpus("split/pages.pdf")?
        .split(&by_pages(3))?
        .next()?
        .ok_or("no part")?;
    let mut third = PageOptions::default();
    third.index = 2;
    drop(nested.page(&third)?);
    let child = text(&nested, id(4))?;
    if node != "null" || child != "null" {
        return Err(format!("nodes 2 and 4 of parts: {node}, {child}").into());
    }
    let part = two(true)?.split(&by_pages(1))?.next()?.ok_or("no part")?;
    let before = images(
        &part,
        &text(&part, part.page(&PageOptions::default())?.id()?)?,
    )?;
    let reopened = saved(&part)?;
    let after = images(&reopened, &first_page(&reopened)?)?;
    if before != ["/ImA"] || after != before {
        return Err(format!("{before:?} before saving, {after:?} after").into());
    }
    Ok(())
}

/// A part's pages read before saving are its own (ISO 32000-2:2020, 7.7.3).
///
/// # Errors
///
/// If a call fails or a page's box or rotation differs.
#[test]
fn a_parts_pages_are_its_own_before_saving() -> Result<(), Box<dyn Error>> {
    let parts = corpus("split/pages.pdf")?.split(&by_pages(2))?;
    let _first = parts.next()?;
    let second = parts.next()?.ok_or("no part")?;
    same(&every(&second)?, SOURCE_PAGES.get(2..4).unwrap_or_default())?;
    Ok(())
}

/// An inserted page's reference past the source's objects, or to its object 0, is null
/// (ISO 32000-2:2020, 7.3.10).
///
/// # Errors
///
/// If a call fails or the inserted page gives other than null for `X` and `Y`.
#[test]
fn a_reference_past_the_sources_objects_is_inserted_as_null() -> Result<(), Box<dyn Error>> {
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /X 9 0 R /Y 0 0 R >>",
    ];
    let target = corpus("insert/target.pdf")?;
    target.insert_pages(
        &opened(pdf::file("2.0", "\r\n", &objects))?,
        &InsertPagesOptions::default(),
    )?;
    let mut last = PageOptions::default();
    last.index = target.page_count()?.saturating_sub(1);
    let page = text(&target, target.page(&last)?.id()?)?;
    if !page.contains("/X null") || !page.contains("/Y null") {
        return Err(format!("inserted page {page}").into());
    }
    Ok(())
}

/// A part refused for a link that would be lost is refused again, not skipped (ISO 32000-2:2020,
/// 12.3.2.2).
///
/// # Errors
///
/// If a call fails or a part is not refused with `LossRefused`.
#[test]
fn a_refused_part_is_not_skipped() -> Result<(), Box<dyn Error>> {
    let parts = corpus("split/outside-link.pdf")?.split(&by_pages(1))?;
    for _ in 0_u8..2 {
        let code = parts.next().err().map(|error| error.code());
        if code != Some(ErrorCode::LossRefused) {
            return Err(format!("{code:?}, not LossRefused").into());
        }
    }
    Ok(())
}

/// Both copies of a page inserted twice keep its annotations written in place (ISO 32000-2:2020,
/// 7.7.3.2, 12.5.2).
///
/// # Errors
///
/// If a call fails or a copy lacks one.
#[test]
fn a_repeated_page_keeps_annotations_in_place() -> Result<(), Box<dyn Error>> {
    let source = corpus("redact/annotations-direct.pdf")?;
    let target = Document::create(None, &CreateOptions::default())?;
    let mut options = InsertPagesOptions::default();
    options.pages = Some(vec![0, 0]);
    target.insert_pages(&source, &options)?;
    for index in 0..2 {
        let mut at = PageOptions::default();
        at.index = index;
        let page = text(&target, target.page(&at)?.id()?)?;
        if page.matches("/Subtype /Text").count() != 3 {
            return Err(format!("page {index}: {page}").into());
        }
    }
    Ok(())
}

/// The copies of a page inserted twice have annotations of their own that refer to each other.
///
/// The second page's note's pop-up is its own, whose parent is that note and which the note's
/// action hides, and its reply written in place answers that note (ISO 32000-2:2020, 12.5.2,
/// 12.5.6.4, 12.5.6.14, 12.6.4.10).
///
/// # Errors
///
/// If a call fails or an annotation refers to another page's.
#[test]
fn a_repeated_pages_annotations_refer_to_each_other() -> Result<(), Box<dyn Error>> {
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /MediaBox [0 0 612 792] /Count 1 /Kids [3 0 R] >>",
        "<< /Type /Page /Parent 2 0 R /Annots [4 0 R 5 0 R << /Type /Annot /Subtype /Square /Rect [0 0 9 9] /P 3 0 R /IRT 4 0 R >>] >>",
        "<< /Type /Annot /Subtype /Text /Rect [0 0 9 9] /P 3 0 R /Popup 5 0 R /A << /S /Hide /T [5 0 R] >> >>",
        "<< /Type /Annot /Subtype /Popup /Rect [9 9 99 99] /P 3 0 R /Parent 4 0 R >>",
    ]
    .map(String::from);
    let source = open_counted(&Arc::new(Counted::new(&objects, 0..0)))?;
    let target = Document::create(None, &CreateOptions::default())?;
    let mut options = InsertPagesOptions::default();
    options.pages = Some(vec![0, 0]);
    target.insert_pages(&source, &options)?;
    let mut seen = Vec::new();
    for index in 0..2 {
        let mut at = PageOptions::default();
        at.index = index;
        let page = target.page(&at)?.id()?;
        let written_page = text(&target, page)?;
        let (listing, reply) = written_page
            .split_once(" << ")
            .ok_or_else(|| format!("page {index} lacks its reply"))?;
        let [note, popup] = listed(listing, "/Annots")?[..] else {
            return Err(format!("page {index} lacks two annotations").into());
        };
        let (written, shown) = (text(&target, note)?, text(&target, popup)?);
        if referred(&written, "/Popup")? != popup
            || referred(reply, "/IRT")? != note
            || referred(reply, "/P")? != page
            || listed(&written, "/T")? != [popup]
            || referred(&shown, "/Parent")? != note
            || referred(&written, "/P")? != page
            || referred(&shown, "/P")? != page
        {
            return Err(format!("page {index}'s annotations refer elsewhere").into());
        }
        seen.extend([note, popup]);
    }
    seen.sort_unstable_by_key(|found| found.number);
    seen.dedup();
    if seen.len() != 4 {
        return Err("the pages share annotations".into());
    }
    Ok(())
}

/// Under depth limit 2, the 4,097th appended blank page, past two full levels of 64 kids, is
/// the last page (ISO 32000-2:2020, 7.7.3.2).
///
/// # Errors
///
/// If a call fails or the last page is not the one appended.
#[test]
fn an_append_past_full_levels_at_the_depth_limit_is_the_last_page() -> Result<(), Box<dyn Error>> {
    let mut limits = ResourcePolicyOptions::default();
    limits.depth_limit = Some(2);
    let document = Document::create(
        Some(&ResourcePolicy::new(&limits)?),
        &CreateOptions::default(),
    )?;
    for _ in 0_u16..4_096 {
        drop(document.insert_blank_page(&InsertBlankPageOptions::default())?);
    }
    let appended = document.insert_blank_page(&InsertBlankPageOptions::default())?;
    let mut options = PageOptions::default();
    options.index = 4_096;
    if document.page(&options)?.id()? != appended.id()? {
        return Err("the last page is not the one appended".into());
    }
    Ok(())
}

/// An edit succeeds while a split's cursor and a part of it live, which then fail with
/// `StaleHandle`; a split after the edit reads the document as edited (handles ADR).
///
/// # Errors
///
/// If a call fails, the part or split is not stale, or a later split misses the edit.
#[test]
fn an_edit_makes_a_split_stale() -> Result<(), Box<dyn Error>> {
    let document = corpus("split/pages.pdf")?;
    let parts = document.split(&by_pages(2))?;
    let part = parts.next()?.ok_or("no part")?;
    drop(document.insert_blank_page(&InsertBlankPageOptions::default())?);
    let stale = Some(ErrorCode::StaleHandle);
    if part.page_count().err().map(|error| error.code()) != stale {
        return Err("a part made before an edit was used".into());
    }
    if parts.next().err().map(|error| error.code()) != stale {
        return Err("a split made before an edit went on".into());
    }
    let after = document.split(&by_pages(7))?.next()?.ok_or("no part")?;
    if after.page_count()? != 6 {
        return Err("a split after an edit missed it".into());
    }
    Ok(())
}

/// A document imposed from another reads it as a split part does: after the source's next edit
/// it is stale, and one imposed after the edit holds the edit (handles ADR).
///
/// # Errors
///
/// If a call fails, the imposed document is read or saved after the edit, or the later one
/// misses it.
#[test]
fn an_edit_makes_an_imposed_document_stale() -> Result<(), Box<dyn Error>> {
    let document = corpus("split/pages.pdf")?;
    let mut alone = ImposeOptions::default();
    alone.columns = Some(1);
    let imposed = document.impose(None, &alone)?;
    if imposed.page_count()? != 5 {
        return Err("five pages one to a sheet made other than five sheets".into());
    }
    drop(document.insert_blank_page(&InsertBlankPageOptions::default())?);
    let stale = Some(ErrorCode::StaleHandle);
    if imposed.page_count().err().map(|error| error.code()) != stale
        || bytes(&imposed).err().map(|error| error.code()) != stale
    {
        return Err("a document imposed before an edit was used".into());
    }
    if document.impose(None, &alone)?.page_count()? != 6 {
        return Err("a document imposed after an edit missed it".into());
    }
    Ok(())
}

/// After an edit, a page whose `Parent` is a reference to a reference keeps its inherited crop
/// box and rotation; one whose `Parent` refers to an integer is malformed (ISO 32000-2:2020,
/// 7.3.10, 7.7.3.4).
///
/// # Errors
///
/// If a call fails, the crop box differs or the other page is not `Malformed`.
#[test]
fn an_edited_page_inherits_through_a_parent_behind_a_reference() -> Result<(), Box<dyn Error>> {
    let mut options = PageOptions::default();
    options.index = 0;
    let crop = |path: &str| -> Result<String, PdfError> {
        let document = corpus(path)?;
        drop(document.insert_blank_page(&blank(200.0, 100.0, None))?);
        describe(&document.page(&options)?, Boundary::Crop)
    };
    same(
        &[crop("split/parent-behind-reference.pdf")?],
        &["10 10 180 280 90"],
    )?;
    let code = crop("split/parent-not-dictionary.pdf")
        .err()
        .map(|error| error.code());
    if code != Some(ErrorCode::Malformed) {
        return Err(format!("{code:?}, not Malformed").into());
    }
    Ok(())
}

/// A part split from a document before pages are inserted into it is stale after: inserting
/// it fails `StaleHandle` and changes nothing (handles ADR).
///
/// # Errors
///
/// If a call fails or the part inserts.
#[test]
fn an_insert_makes_a_split_stale() -> Result<(), Box<dyn Error>> {
    let document = corpus("split/pages.pdf")?;
    let part = document.split(&by_pages(2))?.next()?.ok_or("no part")?;
    document.insert_pages(
        &corpus("insert/inherited.pdf")?,
        &InsertPagesOptions::default(),
    )?;
    let target = corpus("insert/target.pdf")?;
    let inserted = target.insert_pages(&part, &InsertPagesOptions::default());
    if inserted.err().map(|error| error.code()) != Some(ErrorCode::StaleHandle)
        || target.has_changes()?
    {
        return Err("a part made before an insert was inserted".into());
    }
    Ok(())
}

/// Appending a document 200 times keeps a page tree whose appended pages take nothing from the
/// target's root.
///
/// Each node is of type `Pages`, each kid's `Parent` is the node holding it, no node holds over
/// 128 kids, no page is more than 4 deep, as two levels of 64 kids below the root and each
/// source's root hold 202 pages, and the pages appended, which give none, take neither the 270°
/// rotation, the resources nor the crop box the target's root gives (ISO 32000-2:2020, 7.7.3.2,
/// 7.7.3.3, 7.7.3.4).
///
/// # Errors
///
/// If a call fails or the tree, a page's box or a page's inherited attributes differ.
#[test]
fn appended_documents_keep_a_page_tree() -> Result<(), Box<dyn Error>> {
    let target = corpus("insert/target.pdf")?;
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Count 1 /Kids [3 0 R] >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 10 20] >>",
    ]
    .map(String::from);
    let source = open_counted(&Arc::new(Counted::new(&objects, 0..0)))?;
    for _ in 0_u8..200 {
        target.insert_pages(&source, &InsertPagesOptions::default())?;
    }
    let mut expected = vec!["0 0 100 50 270"; 2];
    expected.resize(202, "0 0 10 20 0");
    same(&every(&target)?, &expected)?;
    let mut nodes = vec![(
        referred(&text(&target, target.catalog()?)?, "/Pages")?,
        0_u8,
    )];
    let mut pages = 0_usize;
    while let Some((node, depth)) = nodes.pop() {
        let held = text(&target, node)?;
        if !held.contains("/Kids") {
            if depth > 4 {
                return Err(format!("page {pages} is {depth} deep").into());
            }
            let rotation = nearest(&target, &held, "/Rotate")?;
            let resources = nearest(&target, &held, "/Resources")?;
            let own = pages >= 2;
            if own != (rotation == "0" && resources == "<<>>") {
                return Err(
                    format!("page {pages}: /Rotate {rotation} /Resources {resources}").into(),
                );
            }
            pages = pages.saturating_add(1);
            continue;
        }
        let kids = listed(&held, "/Kids")?;
        if kids.len() > 128 || !held.contains("/Type /Pages") {
            return Err(format!("node {}: {held}", node.number).into());
        }
        for &kid in kids.iter().rev() {
            if referred(&text(&target, kid)?, "/Parent")? != node {
                return Err(format!("kid {} has another parent", kid.number).into());
            }
            nodes.push((kid, depth.saturating_add(1)));
        }
    }
    Ok(())
}

/// Appending pages to a flat page tree reads no page already there.
///
/// # Errors
///
/// If a call fails, the whole file is read or the page count is wrong.
#[test]
fn appending_pages_reads_no_other_page() -> Result<(), Box<dyn Error>> {
    let flat = Arc::new(Counted::flat());
    let document = open_counted(&flat)?;
    let before = flat.served.load(Ordering::Relaxed);
    for _ in 0_u8..64 {
        drop(document.insert_blank_page(&InsertBlankPageOptions::default())?);
    }
    let read = flat.served.load(Ordering::Relaxed).saturating_sub(before);
    if read >= flat.bytes.len() || document.page_count()? != 4_160 {
        return Err(format!("{read} bytes read").into());
    }
    Ok(())
}

/// A blank page of `width` × `height` points at `index`, or the end.
fn blank(width: f64, height: f64, index: Option<u32>) -> InsertBlankPageOptions {
    let mut options = InsertBlankPageOptions::default();
    options.width = Some(width);
    options.height = Some(height);
    options.index = index;
    options
}

/// A split by `count` pages.
fn by_pages(count: u32) -> SplitOptions {
    let mut options = SplitOptions::default();
    options.by = SplitBy::Pages;
    options.count = count;
    options
}

/// `document` saved to memory with the default options.
///
/// # Errors
///
/// The error of the first call that fails.
fn bytes(document: &Document) -> Result<Vec<u8>, PdfError> {
    let sink = Sink::in_memory(&MemorySinkOptions::default())?;
    let _report = document.save(&sink, None, &SaveOptions::default())?;
    sink.take_bytes()
}

/// A structure tree and an attachments tree that refer to null are absent: the split is not
/// refused and its part keeps `MarkInfo` (ISO 32000-2:2020, 7.3.10, 7.7.4, 14.7.1).
///
/// # Errors
///
/// If a call fails or the part lacks `MarkInfo`.
#[test]
fn catalog_entries_referring_to_null_are_absent() -> Result<(), Box<dyn Error>> {
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R /MarkInfo << /Marked true >> /StructTreeRoot 4 0 R \
         /Names << /EmbeddedFiles 4 0 R >> >>",
        "<< /Type /Pages /Count 1 /Kids [3 0 R] >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>",
        "null",
    ]
    .map(String::from);
    let part = open_counted(&Arc::new(Counted::new(&objects, 0..0)))?
        .split(&by_pages(1))?
        .next()?
        .ok_or("no part")?;
    if !text(&part, part.catalog()?)?.contains("/MarkInfo") {
        return Err("a part left out MarkInfo".into());
    }
    Ok(())
}

/// A changed document reads a page that is its own `Parent` as its own: the search for its inherited crop box and
/// rotation stops at the page and warns (ISO 32000-2:2020, 7.7.3.4).
///
/// # Errors
///
/// If a call fails, the crop box differs or no 7.7.3.4 warning comes.
#[test]
fn changed_documents_stop_at_a_page_its_own_parent() -> Result<(), Box<dyn Error>> {
    let document = corpus("pages/own-parent-dense-mutated.pdf")?;
    drop(document.insert_blank_page(&blank(200.0, 100.0, None))?);
    same(
        &[describe(
            &document.page(&PageOptions::default())?,
            Boundary::Crop,
        )?],
        &["0 0 100 100 0"],
    )?;
    let found = document.warnings()?;
    let mut clauses = Vec::new();
    while let Some(deviation) = found.next()? {
        clauses.push(deviation.clause);
    }
    if !clauses
        .iter()
        .any(|clause| clause == "ISO 32000-2:2020, 7.7.3.4")
    {
        return Err(format!("warnings {clauses:?}").into());
    }
    Ok(())
}

/// Opens the corpus file `relative`.
///
/// # Errors
///
/// The error of the first call that fails.
fn corpus(relative: &str) -> Result<Document, PdfError> {
    let mut options = FileSourceOptions::default();
    options.file = PathBuf::from(format!("{CORPUS}/{relative}"));
    Document::open(&Source::from_file(&options)?, None, &OpenOptions::default())
}

/// A created document's pages, and the page `insert_blank_page` gives, read before saving
/// (ISO 32000-2:2020, 7.7.3.3).
///
/// # Errors
///
/// If a call fails or a page's box or rotation differs.
#[test]
fn created_pages_read_before_saving() -> Result<(), Box<dyn Error>> {
    let document = Document::create(None, &CreateOptions::default())?;
    let inserted = document.insert_blank_page(&blank(200.0, 100.0, None))?;
    same(&[describe(&inserted, Boundary::Media)?], &["0 0 200 100 0"])?;
    drop(document.insert_blank_page(&blank(300.0, 400.0, Some(0)))?);
    same(&every(&document)?, &["0 0 300 400 0", "0 0 200 100 0"])?;
    Ok(())
}

/// The data of stream `id` of `document`, decoded when `decode`.
///
/// # Errors
///
/// The error of the first call that fails.
fn data(document: &Document, id: ObjectId, decode: bool) -> Result<Vec<u8>, PdfError> {
    let sink = Sink::in_memory(&MemorySinkOptions::default())?;
    let mut options = StreamDataOptions::default();
    options.id = id;
    options.decode = decode;
    document.stream_data(&sink, &options)?;
    sink.take_bytes()
}

/// `page`'s boundary `kind` as `x y width height`, and its rotation.
///
/// # Errors
///
/// The error of the first call that fails.
fn describe(page: &Page, kind: Boundary) -> Result<String, PdfError> {
    let mut options = BoundaryOptions::default();
    options.kind = kind;
    let rect = page.boundary(&options)?;
    Ok(format!(
        "{} {} {} {} {}",
        rect.x,
        rect.y,
        rect.width,
        rect.height,
        page.rotation()?
    ))
}

/// Draws a triangle of `opacity` on `page`.
///
/// # Errors
///
/// If the call fails.
fn draw(page: &Page, opacity: f64) -> Result<(), PdfError> {
    let mut options = DrawPathOptions::default();
    options.path = "M0 0H1V1".into();
    options.fill = "#000".into();
    options.opacity = Some(opacity);
    page.draw_path(None, &options)
}

/// Images drawn on a page read before saving.
///
/// A JPEG's bytes unchanged, a PNG's samples as after saving, as many as its header gives, with
/// the content painting them (ISO 32000-2:2020, 7.4.8, 8.9.5; ISO/IEC 15948:2004, 11.2.2).
///
/// # Errors
///
/// If a call fails or an image or the content reads wrong.
#[test]
fn drawn_images_read_before_saving() -> Result<(), Box<dyn Error>> {
    let document = Document::create(None, &CreateOptions::default())?;
    let page = document.insert_blank_page(&InsertBlankPageOptions::default())?;
    let jpeg = fs::read(format!("{CORPUS}/images/baseline-rgb.jpg"))?;
    let png = fs::read(format!("{CORPUS}/images/c2-b8.png"))?;
    for image in [&jpeg, &png] {
        let mut options = BytesSourceOptions::default();
        options.bytes = Arc::new(image.clone());
        page.draw_image(
            &Source::from_bytes(&options)?,
            None,
            None,
            &DrawImageOptions::default(),
        )?;
    }
    let drawn = first_page(&document)?;
    let content = data(&document, referred(&drawn, "/Contents")?, false)?;
    let painted = referred(&drawn, "/Im1")?;
    let length = format!("/Length {}", jpeg.len());
    if !content.ends_with(b"/Im1 Do Q\n")
        || data(&document, painted, false)? != jpeg
        || !text(&document, painted)?.contains(&length)
    {
        return Err("a drawn JPEG read wrong".into());
    }
    let samples = data(&document, referred(&drawn, "/Im2")?, true)?;
    // IHDR's width and height, big-endian, at bytes 16 and 20 (ISO/IEC 15948:2004, 11.2.2).
    let header = |at: usize| {
        png.get(at..at.saturating_add(4))
            .unwrap_or_default()
            .iter()
            .fold(0_u32, |value, &byte| {
                value.wrapping_shl(8) | u32::from(byte)
            })
    };
    let size = usize::try_from(header(16).saturating_mul(header(20)).saturating_mul(3))?;
    let reopened = saved(&document)?;
    let after = data(&reopened, referred(&first_page(&reopened)?, "/Im2")?, true)?;
    if samples.len() != size || samples != after {
        return Err("a drawn PNG's samples read wrong".into());
    }
    Ok(())
}

/// Draws of one opacity on a page share a graphics state (ISO 32000-2:2020, 8.4.5).
///
/// # Errors
///
/// If a call fails or the page has none or two.
#[test]
fn draws_share_a_graphics_state() -> Result<(), Box<dyn Error>> {
    let document = one_page()?;
    let page = document.page(&PageOptions::default())?;
    draw(&page, 0.5)?;
    draw(&page, 0.5)?;
    let drawn = first_page(&document)?;
    if drawn.matches("/ca 0.5").count() == 1 {
        Ok(())
    } else {
        Err(drawn.into())
    }
}

/// Drawing on eight pages that share content with a `Q` without its `q` saves at most one more
/// stream of it (ISO 32000-2:2020, 7.8.2, 8.4.2).
///
/// # Errors
///
/// If a call fails or the file doubles.
#[test]
fn draws_share_content_changed_alike() -> Result<(), Box<dyn Error>> {
    let content: Vec<String> = (0..10_000_u32).map(|at| format!("{at} 0 m")).collect();
    let page = b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 9 9] /Contents 3 0 R >>";
    let kids: Vec<String> = (4..12_u32).map(|at| format!("{at} 0 R")).collect();
    let mut objects = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        format!("<< /Type /Pages /Count 8 /Kids [{}] >>", kids.join(" ")).into_bytes(),
        pdf::stream("", format!("Q {}", content.join(" ")).as_bytes()),
    ];
    objects.resize(11, page.to_vec());
    let file = pdf::file("2.0", "\r\n", &objects);
    let length = file.len();
    let document = opened(file)?;
    for index in 0..8 {
        let mut options = PageOptions::default();
        options.index = index;
        draw(&document.page(&options)?, 1.0)?;
    }
    let after = bytes(&document)?.len();
    if after < length.saturating_mul(2) {
        Ok(())
    } else {
        Err(format!("{length} bytes became {after}").into())
    }
}

/// Each page of `document`, as [`describe`] gives its crop box.
///
/// # Errors
///
/// The error of the first call that fails.
fn every(document: &Document) -> Result<Vec<String>, PdfError> {
    (0..document.page_count()?)
        .map(|index| {
            let mut options = PageOptions::default();
            options.index = index;
            describe(&document.page(&options)?, Boundary::Crop)
        })
        .collect()
}

/// 50 pages inheriting one direct resources dictionary, each using all of it, share it once in a
/// saved part and after `insert_pages` lists them (ISO 32000-2:2020, 7.7.3.4, 7.8.3).
///
/// A part's page edited before saving keeps it.
///
/// # Errors
///
/// If a call fails, the edited page lacks it or a saved file holds it other than once.
#[test]
fn fifty_pages_share_one_inherited_resources_dictionary() -> Result<(), Box<dyn Error>> {
    const FONT: &[u8] = b"/UNIQUEF";
    let pages: Vec<(&str, Vec<u8>)> = (0_u32..50)
        .map(|page| {
            let content = format!("BT /UNIQUEF 12 Tf (page {page}) Tj ET");
            ("", pdf::stream("", content.as_bytes()))
        })
        .collect();
    let font = [b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec()];
    let fifty = || source(true, "<< /Font << /UNIQUEF 6 0 R >> >>", &pages, &font);
    let part = fifty()?.split(&by_pages(50))?.next()?.ok_or("no part")?;
    let mut turn = SetRotationOptions::default();
    turn.degrees = 90;
    part.page(&PageOptions::default())?.set_rotation(&turn)?;
    let reopened = saved(&part)?;
    let page = text(&reopened, reopened.page(&PageOptions::default())?.id()?)?;
    if !text(&reopened, referred(&page, "/Resources")?)?.contains("/UNIQUEF") {
        return Err(format!("a page edited before saving lost its resources: {page}").into());
    }
    let target = one_page()?;
    let mut options = InsertPagesOptions::default();
    options.pages = Some((0..50).collect());
    target.insert_pages(&fifty()?, &options)?;
    for (name, document) in [("part", &part), ("insert", &target)] {
        let written = bytes(document)?;
        let count = written
            .windows(FONT.len())
            .filter(|&window| window == FONT)
            .count();
        // An uncompressed save names it once in each of 50 content streams and once in the dictionary.
        if count != 51 {
            return Err(format!("{name}: /UNIQUEF written {count} times").into());
        }
    }
    Ok(())
}

/// The first page of `document`, found from its catalog by `object`.
///
/// # Errors
///
/// If a call fails or the catalog or page tree node lacks its reference.
fn first_page(document: &Document) -> Result<String, Box<dyn Error>> {
    let catalog = text(document, document.catalog()?)?;
    let pages = text(document, referred(&catalog, "/Pages")?)?;
    Ok(text(document, referred(&pages, "/Kids")?)?)
}

/// Object `number`, generation 0.
fn id(number: u32) -> ObjectId {
    let mut found = ObjectId::default();
    found.number = number;
    found
}

/// The images the resources of `page`, PDF syntax of a page of `document`, or else of its nearest
/// ancestor name: `/ImA`, `/ImB` or both (ISO 32000-2:2020, 7.7.3.4, 7.8.3).
///
/// # Errors
///
/// If a call fails or neither it nor an ancestor holds resources naming images.
fn images(document: &Document, page: &str) -> Result<Vec<&'static str>, Box<dyn Error>> {
    let mut held = String::from(page);
    for _ in 0_u8..32 {
        if let Some((_, rest)) = held.split_once("/Resources ") {
            let resources = if rest.starts_with("<<") {
                String::from(rest)
            } else {
                text(document, referred(&held, "/Resources")?)?
            };
            let (_, after) = resources
                .split_once("/XObject ")
                .ok_or_else(|| format!("no /XObject in {resources}"))?;
            let listing = if after.starts_with("<<") {
                String::from(after.split(">>").next().unwrap_or_default())
            } else {
                text(document, referred(&resources, "/XObject")?)?
            };
            return Ok(["/ImA", "/ImB"]
                .into_iter()
                .filter(|name| listing.contains(&format!("{name} ")))
                .collect());
        }
        held = text(document, referred(&held, "/Parent")?)?;
    }
    Err("no /Resources".into())
}

/// Imposing tells its progress once per sheet, the sheets done of all: five pages, two to a
/// sheet, make three.
///
/// # Errors
///
/// If a call fails or the calls differ.
#[test]
fn impose_tells_progress_each_sheet() -> Result<(), Box<dyn Error>> {
    let told = Told::default();
    drop(corpus("split/pages.pdf")?.impose(Some(&told), &ImposeOptions::default())?);
    let calls = told
        .calls
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    if *calls != [(1, 3), (2, 3), (3, 3)] {
        return Err(format!("told {calls:?}").into());
    }
    Ok(())
}

/// Imposed pages sharing a content stream save deduplicated within work the file's size gives.
///
/// As [`imposed_pages_save_within_work_the_file_gives`], with `Deduplicate`, which reads each
/// form's data to compare it before writing one.
///
/// # Errors
///
/// If a call fails, or a save ends otherwise.
#[test]
fn imposed_pages_deduplicated_save_within_work_the_file_gives() -> Result<(), Box<dyn Error>> {
    let mut limits = ResourcePolicyOptions::default();
    limits.decoded_limit = Some(0x4_0000);
    let policy = ResourcePolicy::new(&limits)?;
    let mut save = SaveOptions::default();
    save.optimizations = vec![Optimization::Deduplicate];
    for (shared, expected) in [(false, Ok(())), (true, Err(ErrorCode::LimitExceeded))] {
        let mut options = BytesSourceOptions::default();
        options.bytes = Arc::new(runs(16, shared));
        let document = Document::open(
            &Source::from_bytes(&options)?,
            Some(&policy),
            &OpenOptions::default(),
        )?;
        let imposed = document.impose(None, &ImposeOptions::default())?;
        let sink = Sink::in_memory(&MemorySinkOptions::default())?;
        let found = imposed
            .save(&sink, None, &save)
            .map(drop)
            .map_err(|error| error.code());
        if found != expected {
            return Err(format!("shared {shared}: {found:?}, not {expected:?}").into());
        }
    }
    Ok(())
}

/// Protecting imposed pages takes none of the work their save has: up to 16 [`runs`] pages sharing
/// a content stream end alike saved plain and with RC4 (ISO 32000-2:2020, 7.6.4).
///
/// # Errors
///
/// If a call fails, the saves end otherwise, or all or none succeed.
#[test]
fn imposed_pages_save_alike_when_protected() -> Result<(), Box<dyn Error>> {
    let mut limits = ResourcePolicyOptions::default();
    limits.decoded_limit = Some(0x4_0000);
    let policy = ResourcePolicy::new(&limits)?;
    let mut protect = SaveOptions::default();
    protect.cipher = Some(Cipher::Rc4);
    protect.user_password = String::from("secret");
    let mut saved = 0_usize;
    for pages in 1..=16 {
        let mut options = BytesSourceOptions::default();
        options.bytes = Arc::new(runs(pages, true));
        let document = Document::open(
            &Source::from_bytes(&options)?,
            Some(&policy),
            &OpenOptions::default(),
        )?;
        let imposed = document.impose(None, &ImposeOptions::default())?;
        let plain = bytes(&imposed).map(drop).map_err(|error| error.code());
        let sink = Sink::in_memory(&MemorySinkOptions::default())?;
        let protected = imposed
            .save(&sink, None, &protect)
            .map(drop)
            .map_err(|error| error.code());
        if protected != plain {
            return Err(format!("{pages} pages: {protected:?}, not {plain:?}").into());
        }
        saved = saved.saturating_add(usize::from(plain.is_ok()));
    }
    if saved == 0 || saved == 16 {
        return Err(format!("{saved} of 16 saved").into());
    }
    Ok(())
}

/// Imposed pages sharing a content stream save within work the file's size gives.
///
/// Under a decoded limit of 256 KiB, 16 pages of [`runs`] each drawing its own stream save; 16
/// drawing one shared stream, which each form decodes again, fail `LimitExceeded`.
///
/// # Errors
///
/// If a call fails, or a save ends otherwise.
#[test]
fn imposed_pages_save_within_work_the_file_gives() -> Result<(), Box<dyn Error>> {
    let mut limits = ResourcePolicyOptions::default();
    limits.decoded_limit = Some(0x4_0000);
    let policy = ResourcePolicy::new(&limits)?;
    for (shared, expected) in [(false, Ok(())), (true, Err(ErrorCode::LimitExceeded))] {
        let mut options = BytesSourceOptions::default();
        options.bytes = Arc::new(runs(16, shared));
        let document = Document::open(
            &Source::from_bytes(&options)?,
            Some(&policy),
            &OpenOptions::default(),
        )?;
        let imposed = document.impose(None, &ImposeOptions::default())?;
        let found = bytes(&imposed).map(drop).map_err(|error| error.code());
        if found != expected {
            return Err(format!("shared {shared}: {found:?}, not {expected:?}").into());
        }
    }
    Ok(())
}

/// Imposing leaves its source as it was, whether it refuses to lose the bookmarks or, allowed
/// to, leaves them out, and the source still edits after (ISO 32000-2:2020, 12.3.3).
///
/// # Errors
///
/// If a call fails, the first imposition is not refused, or the source saves or reads otherwise
/// after imposing or misses its edit.
#[test]
fn imposing_leaves_the_source_unchanged() -> Result<(), Box<dyn Error>> {
    let document = corpus("split/bookmarks.pdf")?;
    let before = bytes(&document)?;
    let pages = every(&document)?;
    let refused = document
        .impose(None, &ImposeOptions::default())
        .err()
        .map(|error| error.code());
    if refused != Some(ErrorCode::LossRefused) {
        return Err(format!("{refused:?}, not LossRefused").into());
    }
    let mut lossy = ImposeOptions::default();
    lossy.allow_loss = true;
    drop(bytes(&document.impose(None, &lossy)?)?);
    if document.has_changes()? || bytes(&document)? != before || every(&document)? != pages {
        return Err("imposing changed the source".into());
    }
    drop(document.insert_blank_page(&blank(200.0, 100.0, None))?);
    same(
        &every(&saved(&document)?)?,
        &["0 0 200 200 0", "0 0 200 200 0", "0 0 200 100 0"],
    )?;
    Ok(())
}

/// Imposing reads no page's content, which saving reads: of 8 pages drawing one stream of 64 KiB,
/// less than the stream once (ISO 32000-2:2020, 7.8.2).
///
/// # Errors
///
/// If a call fails or imposing reads the stream.
#[test]
fn imposing_reads_no_content() -> Result<(), Box<dyn Error>> {
    let data = "q Q\n".repeat(0x4000);
    let mut objects = vec![
        String::from("<< /Type /Catalog /Pages 2 0 R >>"),
        String::from(
            "<< /Type /Pages /MediaBox [0 0 100 100] /Count 8 \
             /Kids [4 0 R 5 0 R 6 0 R 7 0 R 8 0 R 9 0 R 10 0 R 11 0 R] >>",
        ),
        String::from_utf8(pdf::stream("", data.as_bytes()))?,
    ];
    objects.resize(
        11,
        String::from("<< /Type /Page /Parent 2 0 R /Contents 3 0 R >>"),
    );
    let counted = Arc::new(Counted::new(&objects, 3..4));
    let document = open_counted(&counted)?;
    let before = counted.watched_served.load(Ordering::Relaxed);
    drop(document.impose(None, &ImposeOptions::default())?);
    let read = counted
        .watched_served
        .load(Ordering::Relaxed)
        .saturating_sub(before);
    if read >= data.len() {
        return Err(format!("{read} bytes of the stream read").into());
    }
    Ok(())
}

/// Inserting pages of a document with form fields follows each annotation that is a reference once,
/// however many pages list it or mentions insert its page (ISO 32000-2:2020, 7.3.10, 12.7.4.1).
///
/// # Errors
///
/// If a call fails or 16 pages or mentions read over twice what one does.
#[test]
fn inserted_annotations_are_followed_once() -> Result<(), Box<dyn Error>> {
    const LISTED: usize = 64;
    const LENGTH: usize = 16;
    const FIRST: usize = 6;
    // `LISTED` chains of `LENGTH` references, each to an annotation, all but their first watched.
    let end = FIRST + LISTED * (LENGTH + 1);
    let watched = FIRST + LISTED..end;
    let read = |pages: usize, mentions: Option<usize>| -> Result<usize, Box<dyn Error>> {
        let refs = |numbers: Range<usize>| -> String {
            let each: Vec<String> = numbers.map(|number| format!("{number} 0 R")).collect();
            each.join(" ")
        };
        let mut objects = vec![
            String::from("<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [4 0 R 5 0 R] >> >>"),
            format!(
                "<< /Type /Pages /MediaBox [0 0 9 9] /Count {pages} /Kids [{}] >>",
                refs(end..end + pages)
            ),
            format!("[{}]", refs(FIRST..FIRST + LISTED)),
            String::from("<< /FT /Sig /T (Signed) /V << /Type /Sig >> >>"),
            String::from("<< /FT /Tx /T (Name) >>"),
        ];
        objects.extend((FIRST + LISTED..end).map(|next| format!("{next} 0 R")));
        objects.resize(
            end - 1,
            String::from("<< /Type /Annot /Subtype /Text /Rect [0 0 9 9] >>"),
        );
        objects.resize(
            end + pages - 1,
            String::from("<< /Type /Page /Parent 2 0 R /Annots 3 0 R >>"),
        );
        let counted = Arc::new(Counted::new(&objects, watched.clone()));
        let source = open_counted(&counted)?;
        let mut options = InsertPagesOptions::default();
        options.allow_loss = true;
        options.pages = mentions.map(|count| vec![0; count]);
        let target = Document::create(None, &CreateOptions::default())?;
        let before = counted.watched_served.load(Ordering::Relaxed);
        target.insert_pages(&source, &options)?;
        Ok(counted.watched_served.load(Ordering::Relaxed) - before)
    };
    for [one, many] in [
        [read(1, None)?, read(16, None)?],
        [read(1, Some(1))?, read(1, Some(16))?],
    ] {
        if one == 0 || many > one * 2 {
            return Err(format!("{many} bytes read, {one} for one").into());
        }
    }
    Ok(())
}

/// Reading an inserted page's encrypted content reads the source as reading it there does,
/// decrypting it once and not again from its start for each piece read (ISO 32000-2:2020, 7.6.3).
///
/// # Errors
///
/// If a call fails or rendering the inserted page reads over twice the bytes.
#[cfg(feature = "rendering")]
#[test]
fn inserted_content_reads_the_source_once() -> Result<(), Box<dyn Error>> {
    let counted = Arc::new(Counted {
        bytes: fs::read(format!("{CORPUS}/encryption/r4-aes-128-long.pdf"))?,
        served: AtomicUsize::new(0),
        watched: 0..0,
        watched_served: AtomicUsize::new(0),
    });
    let read_at: Arc<dyn ReadAt> = Arc::<Counted>::clone(&counted);
    let mut open = OpenOptions::default();
    open.password = String::from("user");
    let source = Document::open(
        &Source::from_read_at(&read_at, &ReadAtSourceOptions::default())?,
        None,
        &open,
    )?;
    let target = Document::create(None, &CreateOptions::default())?;
    let mut options = InsertPagesOptions::default();
    options.allow_loss = true;
    target.insert_pages(&source, &options)?;
    let mut read = [0; 2];
    for (document, count) in [&source, &target].into_iter().zip(&mut read) {
        let sink = Sink::in_memory(&MemorySinkOptions::default())?;
        let before = counted.served.load(Ordering::Relaxed);
        let page = document.page(&PageOptions::default())?;
        page.render(&sink, None, &RenderOptions::default())?;
        *count = counted
            .served
            .load(Ordering::Relaxed)
            .saturating_sub(before);
    }
    if read[1] > read[0].saturating_mul(2) {
        return Err(format!("{} bytes read, {} in the source", read[1], read[0]).into());
    }
    Ok(())
}

/// Inserting form fields, also into their own document, and saving them each read them once.
///
/// Their names clash; saving their source reads them for signatures too (ISO 32000-2:2020, 12.7.4).
///
/// # Errors
///
/// If a call fails, a field is missing, inserting reads over 1.5 times what listing does or saving
/// over 0.75 times what saving the source does.
#[test]
fn inserted_fields_are_read_once_a_call() -> Result<(), Box<dyn Error>> {
    const FIELDS: usize = 512;
    let numbers: Vec<_> = (4..FIELDS + 4).map(|at| format!("{at} 0 R")).collect();
    let mut objects = vec![
        format!(
            "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [{}] >> >>",
            numbers.join(" ")
        ),
        String::from("<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
        String::from("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 9 9] >>"),
    ];
    objects.extend((0..FIELDS).map(|at| format!("<< /FT /Tx /T (f{at}) /V (Ada) >>")));
    let counted = Arc::new(Counted::new(&objects, 4..FIELDS + 4));
    let source = open_counted(&counted)?;
    let target = opened(counted.bytes.clone())?;
    let served = || counted.watched_served.load(Ordering::Relaxed);
    let start = served();
    drop(source.fields()?);
    let listed = served();
    target.insert_pages(&source, &InsertPagesOptions::default())?;
    let inserted = served();
    drop(saved(&source)?);
    let kept = served();
    let fields = saved(&target)?.fields()?;
    let again = served();
    source.insert_pages(&source, &InsertPagesOptions::default())?;
    let itself = served() - again;
    let mut count = 0_usize;
    while fields.next()?.is_some() {
        count += 1;
    }
    let (list, insert) = (listed - start, inserted - listed);
    let (save, resave) = (kept - inserted, again - kept);
    if count != FIELDS * 2 || insert.max(itself) * 2 > list * 3 || resave * 4 > save * 3 {
        let read = [list, insert, itself, save, resave];
        return Err(format!("{count} fields; read {read:?}").into());
    }
    Ok(())
}

/// A sheet inserted from an imposed document draws its page's content, read from the imposed
/// document's source, after that source is edited and closed.
///
/// Its form's data is the page's one content stream (ISO 32000-2:2020, 7.8.2, 8.10).
///
/// # Errors
///
/// If a call fails or the form's data differs.
#[test]
fn inserted_imposed_sheets_draw_their_pages() -> Result<(), Box<dyn Error>> {
    const CONTENT: &[u8] = b"0 0 m 50 50 l S";
    let objects = [
        String::from("<< /Type /Catalog /Pages 2 0 R >>"),
        String::from("<< /Type /Pages /MediaBox [0 0 100 100] /Count 1 /Kids [4 0 R] >>"),
        String::from_utf8(pdf::stream("", CONTENT))?,
        String::from("<< /Type /Page /Parent 2 0 R /Contents 3 0 R >>"),
    ];
    let source = opened(pdf::file("1.7", " \n", &objects))?;
    let target = Document::create(None, &CreateOptions::default())?;
    target.insert_pages(
        &source.impose(None, &ImposeOptions::default())?,
        &InsertPagesOptions::default(),
    )?;
    drop(source.insert_blank_page(&blank(300.0, 400.0, Some(0)))?);
    source.close(&CloseOptions::default())?;
    let reopened = saved(&target)?;
    let sheet = text(&reopened, reopened.page(&PageOptions::default())?.id()?)?;
    let form = data(&reopened, referred(&sheet, "/P1")?, true)?;
    if form.trim_ascii() != CONTENT {
        return Err(format!("form data {:?}", String::from_utf8_lossy(&form)).into());
    }
    Ok(())
}

/// Inserted pages hold no annotation of a page not listed.
///
/// Inserting a page whose annotations name, by `IRT` or `Popup`, annotations of a page not listed
/// is refused; allowed to lose, the target holds none of those nor what only they refer to, and
/// the inserted annotations keep neither those keys nor `RT` (ISO 32000-2:2020, 12.5.6.2,
/// 12.5.6.14).
///
/// # Errors
///
/// If a call fails, the insert is not refused or the saved target holds the wrong text.
#[test]
fn inserted_pages_hold_no_annotation_of_a_page_not_listed() -> Result<(), Box<dyn Error>> {
    let source = notes(true, true, 0)?;
    let mut options = InsertPagesOptions::default();
    options.pages = Some(vec![0]);
    let code = one_page()?
        .insert_pages(&source, &options)
        .err()
        .map(|error| error.code());
    if code != Some(ErrorCode::LossRefused) {
        return Err(format!("{code:?}, not LossRefused").into());
    }
    options.allow_loss = true;
    let target = one_page()?;
    target.insert_pages(&source, &options)?;
    lost(&target)
}

/// Inserted annotations whose `IRT` and `Popup` name annotations of another listed page are not
/// refused and name their copies, while a further page is not listed (ISO 32000-2:2020,
/// 12.5.6.2, 12.5.6.14).
///
/// # Errors
///
/// If a call fails or a reference names another object.
#[test]
fn inserted_pages_keep_replies_and_popups_among_them() -> Result<(), Box<dyn Error>> {
    let target = one_page()?;
    let mut options = InsertPagesOptions::default();
    options.pages = Some(vec![0, 1]);
    target.insert_pages(&notes(true, true, 1)?, &options)?;
    replied(&target, 1)
}

/// A blank page inserted into an opened file is at its index, the others after it, and has its
/// own size and no rotation, whatever its new ancestors set (ISO 32000-2:2020, 7.7.3.4).
///
/// # Errors
///
/// If a call fails or a page's box or rotation differs.
#[test]
fn inserted_pages_keep_their_index_size_and_rotation() -> Result<(), Box<dyn Error>> {
    let document = corpus("split/pages.pdf")?;
    drop(document.insert_blank_page(&blank(200.0, 100.0, Some(2)))?);
    drop(document.insert_blank_page(&blank(300.0, 400.0, Some(0)))?);
    let mut expected = SOURCE_PAGES.to_vec();
    expected.insert(2, "0 0 200 100 0");
    expected.insert(0, "0 0 300 400 0");
    same(&every(&document)?, &expected)?;
    same(&every(&saved(&document)?)?, &expected)?;
    Ok(())
}

/// A page inserted from a source whose pages inherit or share resources brings only those it
/// uses (ISO 32000-2:2020, 7.7.3.4, 7.8.3).
///
/// # Errors
///
/// If a call fails or the saved document holds the wrong image.
#[test]
fn inserted_pages_leave_out_resources_only_other_pages_use() -> Result<(), Box<dyn Error>> {
    for inherited in [true, false] {
        let target = Document::create(None, &CreateOptions::default())?;
        let mut options = InsertPagesOptions::default();
        options.pages = Some(vec![0]);
        target.insert_pages(&two(inherited)?, &options)?;
        kept(&target).map_err(|error| format!("inherited {inherited}: {error}"))?;
    }
    Ok(())
}

/// Inserted pages stay as they were when the source is edited and closed.
///
/// The source is edited through another handle; the target saves the same bytes after as before
/// (ISO 32000-2:2020, 7.7.3.2, 7.7.3.4).
///
/// # Errors
///
/// If a call fails, the saves differ or a page's box or rotation differs.
#[test]
fn inserted_pages_outlive_the_source() -> Result<(), Box<dyn Error>> {
    let target = corpus("insert/target.pdf")?;
    let source = corpus("insert/inherited.pdf")?;
    target.insert_pages(&source, &InsertPagesOptions::default())?;
    let before = bytes(&target)?;
    let other = source.clone();
    drop(other.insert_blank_page(&blank(300.0, 400.0, Some(0)))?);
    let mut image = BytesSourceOptions::default();
    image.bytes = Arc::new(fs::read(format!("{CORPUS}/images/baseline-rgb.jpg"))?);
    let mut second = PageOptions::default();
    second.index = 1;
    other.page(&second)?.draw_image(
        &Source::from_bytes(&image)?,
        None,
        None,
        &DrawImageOptions::default(),
    )?;
    source.close(&CloseOptions::default())?;
    if bytes(&target)? != before {
        return Err("the target saved other bytes after the source changed".into());
    }
    // The target's pages, 100 × 50 cropped and rotated 270 by its root, then the source's.
    same(
        &every(&saved(&target)?)?,
        &[
            "0 0 100 50 270",
            "0 0 100 50 270",
            "0 0 200 300 0",
            "10 20 180 260 90",
            "10 20 180 260 180",
        ],
    )?;
    Ok(())
}

/// Fails unless `document` saved holds [`USED`] and not [`UNUSED`].
///
/// # Errors
///
/// If a call fails or the saved bytes hold the wrong image.
fn kept(document: &Document) -> Result<(), Box<dyn Error>> {
    let written = bytes(document)?;
    let holds = |data: &[u8]| written.windows(data.len()).any(|window| window == data);
    match (holds(USED), holds(UNUSED)) {
        (true, false) => Ok(()),
        found => Err(format!("ImA, ImB written: {found:?}").into()),
    }
}

/// The references of the array after `key` in the PDF syntax `syntax`.
///
/// # Errors
///
/// If `syntax` lacks `key` or an array of references after it.
fn listed(syntax: &str, key: &str) -> Result<Vec<ObjectId>, Box<dyn Error>> {
    let rest = syntax
        .split(&format!("{key} ["))
        .nth(1)
        .and_then(|after| after.split(']').next())
        .ok_or_else(|| format!("no {key} array in {syntax}"))?;
    let words: Vec<&str> = rest.split_whitespace().collect();
    words
        .chunks(3)
        .map(|reference| match *reference {
            [number, generation, "R"] => {
                let mut found = id(number.parse()?);
                found.generation = generation.parse()?;
                Ok(found)
            }
            _ => Err(format!("not a reference in {rest}").into()),
        })
        .collect()
}

/// Fails unless `document` saved holds [`notes`]' notes of page 1 and nothing of page 2's, nor
/// `IRT`, `RT` or `Popup`.
///
/// # Errors
///
/// If a call fails or the saved bytes hold the wrong text.
fn lost(document: &Document) -> Result<(), Box<dyn Error>> {
    let written = bytes(document)?;
    let holds = |text: &str| {
        let data = text.as_bytes();
        written.windows(data.len()).any(|window| window == data)
    };
    let missing = ["KEPTREPLY", "KEPTNOTE"]
        .into_iter()
        .filter(|kept| !holds(kept));
    let left = [
        "SECRETIRT",
        "SECRETAP",
        "SECRETPOP",
        "/IRT",
        "/RT",
        "/Popup",
    ];
    let wrong: Vec<&str> = left
        .into_iter()
        .filter(|held| holds(held))
        .chain(missing)
        .collect();
    if !wrong.is_empty() {
        return Err(format!("held or missing: {wrong:?}").into());
    }
    Ok(())
}

/// Splitting off a page whose links name their destinations and saving it reads the name tree
/// a bounded number of times, not once per link.
///
/// Links by `Dest` in key order over leaves of 32 names, and links by `Dest`, by a `GoTo` action
/// of `AA` and by one after another action, alternating between two leaves (ISO 32000-2:2020,
/// 7.9.6, 12.3.2.4, 12.6.2, 12.6.3, 12.6.4.2).
///
/// # Errors
///
/// If a call fails or a case reads over 64 times the name tree's bytes.
#[test]
fn named_links_read_the_name_tree_a_few_times() -> Result<(), Box<dyn Error>> {
    let alternating: Order = |at| (at & 1).saturating_mul(LINKS >> 1).saturating_add(at >> 1);
    let cases: [(usize, Order, Naming); 4] = [
        (32, |at| at, |name| format!("/Dest {name}")),
        (LINKS >> 1, alternating, |name| format!("/Dest {name}")),
        (LINKS >> 1, alternating, |name| {
            format!("/AA << /U << /S /GoTo /D {name} >> >>")
        }),
        (LINKS >> 1, alternating, |name| {
            format!("/A << /S /URI /URI (u) /Next [<< /S /GoTo /D {name} >>] >>")
        }),
    ];
    for (at, (leaf, order, naming)) in cases.into_iter().enumerate() {
        let named = Arc::new(Counted::named(leaf, order, naming));
        let parts = open_counted(&named)?.split(&by_pages(1))?;
        let part = parts.next()?.ok_or("no part")?;
        let sink = Sink::in_memory(&MemorySinkOptions::default())?;
        let _report = part.save(&sink, None, &SaveOptions::default())?;
        let read = named.watched_served.load(Ordering::Relaxed);
        let tree = named.watched.len();
        if read > 64 * tree {
            return Err(format!("case {at}: {read} bytes of a {tree}-byte name tree read").into());
        }
    }
    Ok(())
}

/// The value after `key` in the PDF syntax `syntax`, a page or page tree node, or else in its
/// nearest ancestor's: a word, or `<<` and `>>` around a dictionary's text without white space.
///
/// # Errors
///
/// If a call fails or neither it nor an ancestor holds `key`.
fn nearest(document: &Document, syntax: &str, key: &str) -> Result<String, Box<dyn Error>> {
    let mut held = String::from(syntax);
    for _ in 0_u8..32 {
        if let Some(rest) = held.split(&format!("{key} ")).nth(1) {
            let word = rest.split_whitespace().next().unwrap_or_default();
            if word != "<<" {
                return Ok(String::from(word));
            }
            let inside = rest.split(">>").next().unwrap_or_default();
            return Ok(format!(
                "{}>>",
                inside.split_whitespace().collect::<String>()
            ));
        }
        held = text(document, referred(&held, "/Parent")?)?;
    }
    Err(format!("no {key}").into())
}

/// `object` and `stream_data` read a part as split and a document as edited, before saving.
///
/// A file of two pages and `blank` more, all kids of the root: page 1 lists text annotations
/// holding `KEPTREPLY`, replying to annotation 7 when `reply`, and `KEPTNOTE`, with pop-up 8 when
/// `pop`; page 2 lists text annotation 7 holding `SECRETIRT`, with an appearance holding
/// `SECRETAP`, and pop-up 8 holding `SECRETPOP` (ISO 32000-2:2020, 7.7.3.3, 12.5.2, 12.5.5,
/// 12.5.6.2, 12.5.6.14).
///
/// # Errors
///
/// The error of the first call that fails.
fn notes(reply: bool, pop: bool, blank: usize) -> Result<Document, PdfError> {
    let kids: Vec<String> = (3..5)
        .chain(10..blank.saturating_add(10))
        .map(|kid| format!("{kid} 0 R"))
        .collect();
    let note = |marker: &str, entries: &str| {
        format!("<< /Type /Annot /Subtype /Text /Rect [0 0 9 9] /Contents ({marker}) {entries} >>")
            .into_bytes()
    };
    let mut objects = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        format!(
            "<< /Type /Pages /MediaBox [0 0 612 792] /Count {} /Kids [{}] >>",
            kids.len(),
            kids.join(" ")
        )
        .into_bytes(),
        b"<< /Type /Page /Parent 2 0 R /Annots [5 0 R 6 0 R] >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /Annots [7 0 R 8 0 R] >>".to_vec(),
        note("KEPTREPLY", if reply { "/IRT 7 0 R /RT /R" } else { "" }),
        note("KEPTNOTE", if pop { "/Popup 8 0 R" } else { "" }),
        note("SECRETIRT", "/AP << /N 9 0 R >>"),
        b"<< /Type /Annot /Subtype /Popup /Rect [9 9 99 99] /NM (SECRETPOP) >>".to_vec(),
        pdf::stream(
            "/Type /XObject /Subtype /Form /BBox [0 0 9 9]",
            b"% SECRETAP\nq Q",
        ),
    ];
    objects.resize(
        blank.saturating_add(9),
        b"<< /Type /Page /Parent 2 0 R >>".to_vec(),
    );
    opened(pdf::file("2.0", "\r\n", &objects))
}

/// The part's page with its inherited attributes its own, another part's page null; after an
/// edit the edit, and the part fails `StaleHandle` (ISO 32000-2:2020, 7.3.10, 7.7.3.4; handles
/// ADR).
///
/// # Errors
///
/// If a call fails or an object reads wrong.
#[test]
fn objects_read_parts_and_edits() -> Result<(), Box<dyn Error>> {
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /MediaBox [0 0 612 792] /Count 2 /Kids [3 0 R 4 0 R] >>",
        "<< /Type /Page /Parent 2 0 R /Contents 5 0 R >>",
        "<< /Type /Page /Parent 2 0 R /Contents 6 0 R >>",
        "<< /Length 3 >>\nstream\nabc\nendstream",
        "<< /Length 3 >>\nstream\ndef\nendstream",
    ]
    .map(String::from);
    let document = open_counted(&Arc::new(Counted::new(&objects, 0..0)))?;
    let part = document.split(&by_pages(1))?.next()?.ok_or("no part")?;
    if !text(&part, id(3))?.contains("/MediaBox [0 0 612 792]") {
        return Err("a part's page does not hold its inherited media box".into());
    }
    if text(&part, id(4))? != "null" || data(&part, id(5), false)? != b"abc" {
        return Err("a part's objects read wrong".into());
    }
    drop(document.insert_blank_page(&InsertBlankPageOptions::default())?);
    if !text(&document, id(2))?.contains("/Count 3") {
        return Err("an edited object read as before the edit".into());
    }
    let codes = [
        text(&part, id(3)).err().map(|error| error.code()),
        data(&part, id(5), false).err().map(|error| error.code()),
    ];
    if codes != [Some(ErrorCode::StaleHandle); 2] {
        return Err(format!("{codes:?}, not StaleHandle").into());
    }
    Ok(())
}

/// A created document of one blank page.
///
/// # Errors
///
/// The error of the first call that fails.
fn one_page() -> Result<Document, PdfError> {
    let document = Document::create(None, &CreateOptions::default())?;
    drop(document.insert_blank_page(&InsertBlankPageOptions::default())?);
    Ok(document)
}

/// Opens `counted`.
///
/// # Errors
///
/// The error of the first call that fails.
fn open_counted(counted: &Arc<Counted>) -> Result<Document, PdfError> {
    let read_at: Arc<dyn ReadAt> = Arc::<Counted>::clone(counted);
    let source = Source::from_read_at(&read_at, &ReadAtSourceOptions::default())?;
    Document::open(&source, None, &OpenOptions::default())
}

/// Opens the file `bytes`.
///
/// # Errors
///
/// The error of the first call that fails.
fn opened(bytes: Vec<u8>) -> Result<Document, PdfError> {
    let mut options = BytesSourceOptions::default();
    options.bytes = Arc::new(bytes);
    Document::open(
        &Source::from_bytes(&options)?,
        None,
        &OpenOptions::default(),
    )
}

/// The object the reference after `key` in the PDF syntax `syntax` refers to, the first of an
/// array.
///
/// # Errors
///
/// If `syntax` lacks `key` or a reference after it.
fn referred(syntax: &str, key: &str) -> Result<ObjectId, Box<dyn Error>> {
    let rest = syntax
        .split(&format!("{key} "))
        .nth(1)
        .ok_or_else(|| format!("no {key} in {syntax}"))?;
    let mut words = rest.trim_start_matches('[').split(' ');
    let mut found = id(words.next().unwrap_or_default().parse()?);
    found.generation = words.next().unwrap_or_default().parse()?;
    Ok(found)
}

/// Checking a split for what its parts would lose reads the root page tree node no more often
/// than splitting with `allow_loss` does (ISO 32000-2:2020, 7.7.2, 7.7.3.2).
///
/// # Errors
///
/// If a call fails or refusing loss reads a root's worth more than allowing it.
#[test]
fn refusing_loss_reads_no_page_tree_node() -> Result<(), Box<dyn Error>> {
    let mut read = [0; 2];
    let mut root = 0;
    for (allow_loss, count) in [false, true].into_iter().zip(&mut read) {
        let flat = Arc::new(Counted::flat());
        let document = open_counted(&flat)?;
        let before = flat.watched_served.load(Ordering::Relaxed);
        let mut options = by_pages(1);
        options.allow_loss = allow_loss;
        drop(document.split(&options)?);
        *count = flat
            .watched_served
            .load(Ordering::Relaxed)
            .saturating_sub(before);
        root = flat.watched.len();
    }
    let [refusing, allowing] = read;
    if refusing.saturating_sub(allowing) >= root {
        return Err(format!("{refusing} bytes of a {root}-byte root read, not {allowing}").into());
    }
    Ok(())
}

/// Fails unless page `index` of `document` saved lists [`notes`]' notes of page 1, replying to
/// and popping up page 2's.
///
/// Their `IRT` and `Popup` name the annotations holding `SECRETIRT` and `SECRETPOP`
/// (ISO 32000-2:2020, 12.5.6.2, 12.5.6.14).
///
/// # Errors
///
/// If a call fails or a reference names another object.
fn replied(document: &Document, index: u32) -> Result<(), Box<dyn Error>> {
    let reopened = saved(document)?;
    let mut at = PageOptions::default();
    at.index = index;
    let page = text(&reopened, reopened.page(&at)?.id()?)?;
    let [replying, noting] = listed(&page, "/Annots")?[..] else {
        return Err(format!("page {index} lacks two annotations: {page}").into());
    };
    let (reply, note) = (text(&reopened, replying)?, text(&reopened, noting)?);
    let target = text(&reopened, referred(&reply, "/IRT")?)?;
    let popup = text(&reopened, referred(&note, "/Popup")?)?;
    if !reply.contains("KEPTREPLY")
        || !target.contains("SECRETIRT")
        || !note.contains("KEPTNOTE")
        || !popup.contains("SECRETPOP")
    {
        return Err(format!("{reply} replies to {target}; {note} pops up {popup}").into());
    }
    Ok(())
}

/// A file of `pages` pages, each drawing 256 KiB of spaces from 4 KiB under `RunLengthDecode`:
/// one stream all share when `shared`, else one each (ISO 32000-2:2020, 7.4.5, 7.8.2).
fn runs(pages: usize, shared: bool) -> Vec<u8> {
    // Each pair is 128 spaces; 128 ends the data.
    let mut data = [129, b' '].repeat(0x800);
    data.push(128);
    let first = pages.saturating_add(3);
    let kids: Vec<String> = (3..first).map(|page| format!("{page} 0 R")).collect();
    let mut objects = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        format!(
            "<< /Type /Pages /MediaBox [0 0 100 100] /Count {pages} /Kids [{}] >>",
            kids.join(" ")
        )
        .into_bytes(),
    ];
    for page in 0..pages {
        let content = first.saturating_add(if shared { 0 } else { page });
        objects
            .push(format!("<< /Type /Page /Parent 2 0 R /Contents {content} 0 R >>").into_bytes());
    }
    let streams = if shared { 1 } else { pages };
    objects.resize(
        objects.len().saturating_add(streams),
        pdf::stream("/Filter /RunLengthDecode", &data),
    );
    pdf::file("1.7", " \n", &objects)
}

/// Fails unless `found` is `expected`.
///
/// # Errors
///
/// If `found` is not `expected`.
fn same(found: &[String], expected: &[&str]) -> Result<(), Box<dyn Error>> {
    if found == expected {
        Ok(())
    } else {
        Err(format!("{found:?}, not {expected:?}").into())
    }
}

/// `document` saved and opened again.
///
/// # Errors
///
/// The error of the first call that fails.
fn saved(document: &Document) -> Result<Document, PdfError> {
    opened(bytes(document)?)
}

/// A file of `pages`, each its entries and content stream, with resources `resources`.
///
/// Catalog 1, root page tree node 2, `resources` 3, image `ImA` 4 of [`USED`], image `ImB` 5 of
/// [`UNUSED`], `extra` from 6, then each page and its content; the pages inherit `resources`
/// from the root when `inherited`, else each refers to object 3 (ISO 32000-2:2020, 7.7.3.4,
/// 7.8.3, 8.9.5).
///
/// # Errors
///
/// The error of the first call that fails.
fn source(
    inherited: bool,
    resources: &str,
    pages: &[(&str, Vec<u8>)],
    extra: &[Vec<u8>],
) -> Result<Document, PdfError> {
    let first = extra.len().saturating_add(6);
    let kids: Vec<String> = (0..pages.len())
        .map(|at| format!("{} 0 R", at.saturating_mul(2).saturating_add(first)))
        .collect();
    let (inheriting, own) = if inherited {
        (format!("/Resources {resources}"), "")
    } else {
        (String::new(), "/Resources 3 0 R")
    };
    let image = "/Type /XObject /Subtype /Image /Width 3 /Height 3 /ColorSpace /DeviceGray \
                 /BitsPerComponent 8";
    let mut objects = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        format!(
            "<< /Type /Pages /MediaBox [0 0 612 792] {inheriting} /Count {} /Kids [{}] >>",
            pages.len(),
            kids.join(" ")
        )
        .into_bytes(),
        resources.as_bytes().to_vec(),
        pdf::stream(image, USED),
        pdf::stream(image, UNUSED),
    ];
    objects.extend_from_slice(extra);
    for (content, &(entries, ref stream)) in (first.saturating_add(1)..).step_by(2).zip(pages) {
        objects.push(
            format!("<< /Type /Page /Parent 2 0 R {own} {entries} /Contents {content} 0 R >>")
                .into_bytes(),
        );
        objects.push(stream.clone());
    }
    opened(pdf::file("2.0", "\r\n", &objects))
}

/// A split refuses a part whose annotation names, by `IRT` or by `Popup`, an annotation of a page
/// in another part (ISO 32000-2:2020, 12.5.6.2, 12.5.6.14).
///
/// # Errors
///
/// If a call fails or a part is not refused with `LossRefused`.
#[test]
fn split_refuses_a_reply_or_popup_into_another_part() -> Result<(), Box<dyn Error>> {
    for (reply, pop) in [(true, false), (false, true)] {
        let code = notes(reply, pop, 0)?
            .split(&by_pages(1))
            .and_then(|parts| parts.next())
            .err()
            .map(|error| error.code());
        if code != Some(ErrorCode::LossRefused) {
            return Err(format!("IRT {reply}, Popup {pop}: {code:?}, not LossRefused").into());
        }
    }
    Ok(())
}

/// Splitting a flat page tree into one part or a part per page and saving every part reads the
/// root node's kids a bounded number of times, not once per new node or part
/// (ISO 32000-2:2020, 7.7.3.2).
///
/// # Errors
///
/// If a call fails or the root is read over 8 times.
#[test]
fn splitting_a_flat_tree_reads_its_kids_a_few_times() -> Result<(), Box<dyn Error>> {
    for count in [4_096, 1] {
        let flat = Arc::new(Counted::flat());
        let parts = open_counted(&flat)?.split(&by_pages(count))?;
        while let Some(part) = parts.next()? {
            let sink = Sink::in_memory(&MemorySinkOptions::default())?;
            let _report = part.save(&sink, None, &SaveOptions::default())?;
        }
        let read = flat.watched_served.load(Ordering::Relaxed);
        let root = flat.watched.len();
        if read > 8 * root {
            return Err(format!("by {count}: {read} bytes of a {root}-byte root read").into());
        }
    }
    Ok(())
}

/// [`one_page`] with 10,000 blank pages appended, and its pages' ids in appended order.
///
/// # Errors
///
/// The error of the first call that fails.
fn ten_thousand_appended() -> Result<(Document, Vec<ObjectId>), PdfError> {
    let document = one_page()?;
    let mut ids = vec![document.page(&PageOptions::default())?.id()?];
    for _ in 0_u16..10_000 {
        ids.push(
            document
                .insert_blank_page(&InsertBlankPageOptions::default())?
                .id()?,
        );
    }
    Ok((document, ids))
}

/// After 10,000 appended blank pages, no page tree node holds over 64 kids and the pages read in
/// appended order (ISO 32000-2:2020, 7.7.3.2).
///
/// # Errors
///
/// If a call fails, a node holds over 64 kids or a page is out of order.
#[test]
fn ten_thousand_blank_pages_keep_small_nodes_in_order() -> Result<(), Box<dyn Error>> {
    let (document, appended) = ten_thousand_appended()?;
    let mut nodes = vec![referred(&text(&document, document.catalog()?)?, "/Pages")?];
    while let Some(node) = nodes.pop() {
        let held = text(&document, node)?;
        if held.contains("/Kids") {
            let kids = listed(&held, "/Kids")?;
            if kids.len() > 64 {
                return Err(format!("node {} holds {} kids", node.number, kids.len()).into());
            }
            nodes.extend(kids);
        }
    }
    for (index, &expected) in (0_u32..).zip(&appended) {
        let mut options = PageOptions::default();
        options.index = index;
        if document.page(&options)?.id()? != expected {
            return Err(format!("page {index} is not the one appended there").into());
        }
    }
    Ok(())
}

/// 10,001 pages saved and reopened under strict keep each node's `Count` the pages under it
/// (ISO 32000-2:2020, 7.7.3.2).
///
/// # Errors
///
/// If a call fails, a `Count` is wrong or the page count is not 10,001.
#[test]
fn ten_thousand_blank_pages_reopen_under_strict() -> Result<(), Box<dyn Error>> {
    /// The pages under `node`.
    ///
    /// # Errors
    ///
    /// If a call fails or a node's `Count` differs from the pages under it.
    fn leaves(document: &Document, node: ObjectId) -> Result<usize, Box<dyn Error>> {
        let held = text(document, node)?;
        if !held.contains("/Kids") {
            return Ok(1);
        }
        let mut under = 0_usize;
        for kid in listed(&held, "/Kids")? {
            under = under.saturating_add(leaves(document, kid)?);
        }
        let count = nearest(document, &held, "/Count")?;
        if count != under.to_string() {
            return Err(format!("node {}: /Count {count}, {under} pages", node.number).into());
        }
        Ok(under)
    }
    let mut source = BytesSourceOptions::default();
    source.bytes = Arc::new(bytes(&ten_thousand_appended()?.0)?);
    let mut options = OpenOptions::default();
    options.strict = true;
    let document = Document::open(&Source::from_bytes(&source)?, None, &options)?;
    let root = referred(&text(&document, document.catalog()?)?, "/Pages")?;
    let pages = leaves(&document, root)?;
    if document.page_count()? != 10_001 || pages != 10_001 {
        return Err(format!("{pages} pages").into());
    }
    Ok(())
}

/// Object `id` of `document` as PDF syntax.
///
/// # Errors
///
/// The error of the first call that fails.
fn text(document: &Document, id: ObjectId) -> Result<String, PdfError> {
    let mut options = ObjectOptions::default();
    options.id = id;
    document.object(&options)
}

/// The issue's file: [`source`] of two pages, the first drawing `ImA`, the second `ImB`.
///
/// # Errors
///
/// The error of the first call that fails.
fn two(inherited: bool) -> Result<Document, PdfError> {
    let pages = [
        ("", pdf::stream("", DRAWS_A)),
        ("", pdf::stream("", DRAWS_B)),
    ];
    source(inherited, IMAGES, &pages, &[])
}
