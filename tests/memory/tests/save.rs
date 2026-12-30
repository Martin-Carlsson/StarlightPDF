//! Peak allocation of saving.

extern crate alloc;

use alloc::sync::Arc;
use core::fmt::Write as _;
use core::iter;
use core::sync::atomic::{AtomicU64, Ordering};
use std::path::Path;
use std::{fs, io};

use starlightpdf::annotations::{AddAnnotationOptions, AnnotationKind};
use starlightpdf::arrange::{SplitBy, SplitOptions};
use starlightpdf::document::{Document, OpenOptions, Optimization, PageOptions, SaveOptions};
use starlightpdf::edit::ApplyRedactionsOptions;
use starlightpdf::input::{BytesSourceOptions, ReadAt, ReadAtSourceOptions, Source};
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf::progress::Progress;
use starlightpdf::rendering::{ColorSpace, RenderOptions};
use starlightpdf::{ErrorCode, PdfError};
use starlightpdf_memory::pdf;
use starlightpdf_memory::{Made, allocated, dropped, peak, policy, retained, zlib};

/// Annotations of [`annotated_file`]'s page.
const ANNOTATIONS: usize = 300;

/// Object streams of [`annotated_file`], its page and annotations members of each in turn.
const ANNOTATION_STREAMS: usize = 3;

/// Most bytes turning grey [`arrays_file`] may hold at once beyond a plain save's peak; measured 584.
const ARRAY_BOUND: usize = 0x1_0000;

/// The decoded limit [`gray_arrays_are_bounded`] saves under.
const ARRAY_LIMIT: u64 = 0x400_0000;

/// Numbers in each array of [`arrays_file`].
const ARRAY_NUMBERS: usize = 200_000;

/// Most bytes turning grey under [`CACHE_LIMIT`] may hold at once beyond a plain save's peak: the limit and its caches
/// of 2 MiB.
const CACHE_BOUND: usize = 0xA0_0000;

/// The decoded limit of [`gray_twice_named_spaces_are_bounded`] and [`gray_shared_glyph_resources_are_bounded`]:
/// 8 MiB.
const CACHE_LIMIT: u64 = 0x80_0000;

/// Most bytes turning grey [`shared_category_file`] under [`CATEGORY_LIMIT`] may hold at once beyond a plain save's
/// peak: the limit and its caches of 2 MiB.
const CATEGORY_BOUND: usize = 0x60_0000;

/// Pairs of forms of [`shared_category_file`].
const CATEGORY_FORMS: usize = 40;

/// The decoded limit of [`gray_shared_category_is_bounded`]: 4 MiB.
const CATEGORY_LIMIT: u64 = 0x40_0000;

/// Spaces of the colour space dictionary all resources of [`shared_category_file`] name beside its two Separation
/// spaces.
const CATEGORY_SPACES: usize = 5_000;

/// Forms of each chain of [`hidden_tree_file`].
const CHAIN: usize = 12;

/// Names of [`chained_names_file`] in [`gray_renamed_names_are_linear`]'s larger file.
const CHAINED: usize = 1_000;

/// Most bytes applying a redaction to [`chained_xref_file`] may hold at once; measured 472,048.
const CHAINED_XREF_BOUND: usize = 0x7_C000;

/// The decoded limit of [`gray_reference_chains_are_bounded_by_render`]: 1 MiB.
const CHAINS_LIMIT: u64 = 0x10_0000;

/// Most bytes saving [`chain_file`] with identical objects stored once may hold at once beyond a plain save's peak;
/// measured 690,534.
const CHAIN_BOUND: usize = 0xB_F000;

/// Most bytes turning grey [`saved_choices_file`] may hold at once beyond a plain save's peak: 3 MiB, as with names of
/// one byte (measured 2,727,153), and 1 MiB, not a copy of the names for each state saved.
const CHOSEN_BOUND: usize = 0x40_0000;

/// The decoded limit of [`gray_saved_choices_are_bounded`]: 16 MiB.
const CHOSEN_LIMIT: u64 = 0x100_0000;

/// Bytes of each name [`saved_choices_file`] chooses.
const CHOSEN_NAME: usize = 20_000;

/// States [`saved_choices_file`] saves after choosing.
const CHOSEN_SAVES: usize = 4_000;

/// Keys of [`clashing_names_file`] in [`gray_renamed_names_are_linear`]'s larger file, and half its draws.
const CLASHING: usize = 1_000;

/// The decoded limit of saving [`competing_file`], 16/9 of what each of its two object streams decodes to.
const COMPETING_LIMIT: u64 = 0x20_0000;

/// Pages of [`competing_file`].
const COMPETING_PAGES: usize = 10;

/// Copies of one graphics state parameter dictionary [`deep_copies_file`] ends with.
const COPIES: usize = 40;

/// The decoded limit [`gray_corpus_peaks_within_plain_save`] and [`gray_limits_work_within_render`] open each corpus
/// file under, the fuzz targets'.
const CORPUS_LIMIT: u64 = 0x10_0000;

/// Most bytes a Gray save of a corpus file under [`CORPUS_LIMIT`] may hold at once beyond what a plain save of it
/// holds.
///
/// Four times the limit, for one decoded stream, its grey rewrite, that rewrite compressed and the state of walking a
/// page's content as a render does, each within the limit.
const CORPUS_SLACK: usize = 0x40_0000;

/// Graphics states the first content stream of [`deep_states_file`] saves (ISO 32000-2:2020, 8.4.2).
const DEPTH: usize = 2_000;

/// Arrays the colour space dictionary of [`direct_spaces_file`] names beside its `DefaultRGB`.
const DIRECT_ARRAYS: usize = 40;

/// Most bytes turning grey [`direct_spaces_file`] under [`DIRECT_LIMIT`] may hold at once beyond a plain save's peak:
/// the limit and its caches of 2 MiB.
const DIRECT_BOUND: usize = 0xC0_0000;

/// Forms of [`category_holders_file`] sharing shadings given directly, and the entries they share.
const DIRECT_HOLDERS: usize = 64;

/// The decoded limit of [`gray_direct_spaces_are_bounded`]: 10 MiB.
const DIRECT_LIMIT: u64 = 0xA0_0000;

/// Numbers of each array of [`direct_spaces_file`].
const DIRECT_NUMBERS: usize = 1_000;

/// Most bytes turning grey under [`DISTINCT_LIMIT`] may hold at once beyond a plain save's peak: the limit and its
/// caches of 2 MiB.
const DISTINCT_BOUND: usize = 0xA0_0000;

/// The decoded limit of [`gray_distinct_streams_are_bounded`]: 8 MiB.
const DISTINCT_LIMIT: u64 = 0x80_0000;

/// Content streams of the one page of [`gray_distinct_streams_are_bounded`].
const DISTINCT_STREAMS: usize = 20_000;

/// Most bytes turning grey [`drawn_shadings_file`] of [`DRAWN_PAGES`] under [`DRAWN_LIMIT`] may hold at once beyond a
/// plain save's peak: the limit and its caches of 2 MiB.
const DRAWN_BOUND: usize = 0x30_0000;

/// The decoded limit of [`gray_drawn_shadings_are_bounded`]: 1 MiB.
const DRAWN_LIMIT: u64 = 0x10_0000;

/// Most bytes turning grey [`drawn_shadings_file`] of [`DRAWN_OWN_PAGES`] under [`DRAWN_OWN_LIMIT`] may hold at once
/// beyond a plain save's peak: the limit and its caches of 2 MiB.
const DRAWN_OWN_BOUND: usize = 0x60_0000;

/// The decoded limit of [`gray_drawn_own_functions_are_bounded`]: 4 MiB.
const DRAWN_OWN_LIMIT: u64 = 0x40_0000;

/// Pages of [`drawn_shadings_file`] under a `DefaultRGB` of [`gray_drawn_own_functions_are_bounded`].
const DRAWN_OWN_PAGES: usize = 20;

/// Pages of [`drawn_shadings_file`] in `DeviceGray` of [`gray_drawn_shadings_are_bounded`].
const DRAWN_PAGES: usize = 40;

/// Axial shadings each page of [`drawn_shadings_file`] paints.
const DRAWN_SHADINGS: usize = 1_000;

/// Shadings of the first page of [`inline_functions_file`].
const FILL_SHADINGS: usize = 1_200;

/// Columns and rows of the image of [`flat_image_file`].
const FLAT: usize = 0x800;

/// Pages of the larger [`flat_tree_file`] of [`subset_flat_tree_is_bounded`] and [`gray_flat_tree_is_bounded`].
const FLAT_PAGES: usize = 2_000;

/// Most bytes subsetting the font of [`padded_font_file`] under a decoded limit of [`FONT_LIMIT`] may hold at once
/// beyond a plain save's peak; measured 4,203,289.
const FONT_BOUND: usize = 0x42_0000;

/// The decoded limit of saving [`padded_font_file`], past what its font program decodes to by under 4 KiB.
const FONT_LIMIT: u64 = 0x40_0000;

/// Most bytes a Gray save of one of [`FUNCTION_FILES`] may hold at once beyond what a render of its pages and a plain
/// save hold, each at its most.
const FUNCTION_BOUND: usize = 0x10_B000;

/// The corpus files of [`gray_function_limits_within_render`].
///
/// [`FUNCTION_SHADINGS`] shadings each, in squares of 1 point, sharing one costly Type 4 function over Domains of their
/// own: axial ones in `CalRGB`, then in `DeviceCMYK` of pushes and pops, of sines, of sines after a square root that
/// never fails and after one failing where none is drawn, then Type 1 ones in `DeviceCMYK` of the last, axial ones in
/// `DeviceRGB` (ISO 32000-2:2020, 8.6.4.3) and radial ones (8.7.4.5.4).
const FUNCTION_FILES: [&str; 8] = [
    "gray-fn-limits.pdf",
    "gray-fn-limits-cmyk.pdf",
    "gray-fn-limits-cmyk-sin.pdf",
    "gray-fn-limits-cmyk-sqrt.pdf",
    "gray-fn-limits-cmyk-fails.pdf",
    "gray-fn-limits-type1.pdf",
    "gray-fn-limits-rgb.pdf",
    "gray-fn-limits-radial.pdf",
];

/// The decoded limit [`gray_function_limits_within_render`] opens each of [`FUNCTION_FILES`] under, at which its page
/// renders.
const FUNCTION_LIMIT: u64 = 0x400_0000;

/// Axial shadings of each of [`FUNCTION_FILES`]: a Gray save may report progress once for each it turns grey, which is
/// progress over objects, not work.
const FUNCTION_SHADINGS: u64 = 90;

/// Progress reports, each at a step of work, a Gray save of one of [`FUNCTION_FILES`] may make for each a render of its
/// pages makes, beside one for each shading it turns grey.
const FUNCTION_WORK: u64 = 4;

/// Glyphs of the font program of [`overlap_file`].
const GLYPHS: u8 = 97;

/// Most bytes saving the file of [`deep_states_file`] with every colour grey may hold at once; measured 1,691,150.
const GRAY_BOUND: usize = 1_703_936;

/// Most bytes saving the file of [`inline_image_file`] with every colour grey may hold at once; measured 340,825.
const GRAY_INLINE_BOUND: usize = 0x6_0000;

/// Most bytes saving the file of [`operands_file`] with every colour grey may hold at once; measured 626,311.
const GRAY_OPERANDS_BOUND: usize = 0xB_0000;

/// Most bytes subsetting the font of [`font_grid_file`] may hold at once beyond a plain save's peak; measured
/// 6,079,903.
const GRID_BOUND: usize = 0x70_0000;

/// Fonts of [`font_grid_file`].
const GRID_FONTS: usize = 400;

/// Forms of [`font_grid_file`] that its hub draws.
const GRID_FORMS: usize = 400;

/// Most bytes turning grey [`held_tints_file`] under [`HELD_LIMIT`] may hold at once beyond a plain save's peak: the
/// limit and its caches of 2 MiB.
const HELD_BOUND: usize = 0x40_0000;

/// Bytes of the inline image of [`held_inline_file`]: 6 MiB.
const HELD_INLINE: usize = 0x60_0000;

/// Most bytes turning grey [`held_inline_file`] under [`HELD_INLINE_LIMIT`] may hold at once beyond a plain save's
/// peak: the limit and its caches of 2 MiB.
const HELD_INLINE_BOUND: usize = 0xA0_0000;

/// The decoded limit of [`gray_inline_held_twice_is_counted`]: 8 MiB.
const HELD_INLINE_LIMIT: u64 = 0x80_0000;

/// The decoded limit of [`gray_held_tints_within`]: 2 MiB.
const HELD_LIMIT: u64 = 0x20_0000;

/// Pages of [`held_tints_file`].
const HELD_PAGES: usize = 40;

/// RGB samples of the tint function of each page of [`held_tints_file`]: 300,000 bytes decoded.
const HELD_SAMPLES: usize = 100_000;

/// Forms of [`category_holders_file`] sharing references, and the entries they share.
const HOLDERS: usize = 1_000;

/// The decoded limit of [`gray_huge_category_is_bounded_by_render`]: 64 KiB, far under the 16,000 entries of the
/// category dictionary the pages share.
const HUGE_CATEGORY_LIMIT: u64 = 0x1_0000;

/// Names of the one dictionary of images of [`shared_images_file`].
const IMAGE_NAMES: usize = 2_000;

/// Shadings of the larger [`inline_functions_file`] of [`gray_inline_functions_allocations_are_bounded`]: few enough
/// that their greys, held in the dictionary listing them, fit in [`INLINE_LIMIT`].
const INLINE_HOLDERS: usize = 200;

/// The decoded limit of [`gray_inline_functions_allocations_are_bounded`] and [`gray_sampled_functions_are_bounded`]:
/// 256 KiB, under what the greys of [`inline_functions_file`]'s first page take.
const INLINE_LIMIT: u64 = 0x4_0000;

/// Bytes [`gray_inline_functions_allocations_are_bounded`] allows beyond four times what the smaller file allocates
/// beyond the file of none.
///
/// Room for buffers growing by doubling with the larger file's shadings.
const INLINE_SLACK: usize = 0x10_0000;

/// Most bytes turning grey [`intent_shadings_file`] under [`INTENT_LIMIT`] may hold at once beyond a plain save's peak:
/// the limit and its caches of 2 MiB.
const INTENT_BOUND: usize = 0x3CB_7000;

/// The decoded limit of [`gray_intent_shadings_are_bounded`]: the lowest 4 KiB multiple at which
/// [`intent_shadings_file`] renders, of a form and of a glyph, but not with its shadings' resources read twice.
const INTENT_LIMIT: u64 = 0x3AB_7000;

/// Shadings of [`intent_shadings_file`].
const INTENT_SHADINGS: usize = 20_000;

/// Most bytes turning grey [`kept_contents_file`] under [`KEPT_LIMIT`] may hold at once: the limit and its caches.
const KEPT_BOUND: usize = 0x60_0000;

/// The decoded limit of saving [`kept_contents_file`]: 4 MiB.
const KEPT_LIMIT: u64 = 0x40_0000;

/// Spaces of [`kept_contents_file`]'s object stream before its last two members, which with them decode to just under
/// [`KEPT_LIMIT`].
const KEPT_PAD: usize = 0x3E_0000;

/// References of the indirect Contents array of [`kept_contents_file`]'s page, 6 bytes each.
const KEPT_REFERENCES: usize = 20_000;

/// RGB samples of the tint function of [`tinted_forms_file`] in [`gray_tinted_forms_spaces_reads_are_bounded`] and
/// [`gray_tinted_forms_tints_reads_are_bounded`]: 1,200,000 bytes stored, more than 1 MiB.
const LARGE_TINT_SAMPLES: usize = 400_000;

/// Objects of [`leading_file`] that refer to its Type 3 font's `CharProcs`.
const LEADING: usize = 4_000;

/// Most bytes turning grey under [`LEADING_LIMIT`] may hold at once beyond a plain save's peak: the limit and 2 MiB.
const LEADING_BOUND: usize = 0x120_0000;

/// The decoded limit of [`gray_leading_copies_are_bounded`]: 16 MiB.
const LEADING_LIMIT: u64 = 0x100_0000;

/// Fill colours [`leading_file`] draws its glyph in.
const LEADING_USES: usize = 100;

/// Page tree nodes of [`deep_tree_file`], within the default depth limit of 256.
const LEVELS: usize = 200;

/// Stitching functions of the chain of [`chain_file`].
const LINKS: usize = 100_000;

/// Annotations of [`large_xref_file`].
const LINKS_COUNT: usize = 100;

/// Colour spaces, graphics state parameter dictionaries, forms and patterns the resources of each page of
/// [`listed_file`] name.
const LISTED: usize = 5_000;

/// Most bytes turning grey [`listed_file`] under [`LISTED_LIMIT`] may hold at once beyond a plain save's peak: the
/// limit, its caches of 2 MiB and 64 KiB.
const LISTED_BOUND: usize = 0x61_0000;

/// The decoded limit of [`gray_listed_resources_are_bounded`]: 4 MiB.
const LISTED_LIMIT: u64 = 0x40_0000;

/// Most bytes turning grey [`own_functions_file`] of [`LISTED_OWN_SHADINGS`] given directly under
/// [`LISTED_OWN_LIMIT`] may hold at once beyond a plain save's peak: the limit and its caches of 2 MiB.
const LISTED_OWN_BOUND: usize = 0xEA_2000;

/// The decoded limit of [`gray_listed_own_functions_are_bounded`]: the lowest 4 KiB multiple at which
/// [`own_functions_file`] of [`LISTED_OWN_SHADINGS`] given directly renders.
const LISTED_OWN_LIMIT: u64 = 0xCA_2000;

/// Shadings of [`own_functions_file`] given directly.
const LISTED_OWN_SHADINGS: usize = 2_000;

/// Shadings of the smaller [`listed_shadings_file`] of [`gray_listed_shadings_reads_are_bounded`].
const LISTED_SHADINGS: usize = 4;

/// Bytes of the name [`long_font_name_file`] gives its font.
const LONG_NAME: usize = 128;

/// Most bytes looking up every page may leave a document holding: 4 MiB of decoded cross-reference and object streams
/// kept for later operations and 1 MiB more.
const LOOKUPS_HELD_BOUND: usize = 0x50_0000;

/// Entries of the cross-reference stream of the [`sectioned_file`] whose pages [`page_lookups_keep_little`] looks up:
/// 8,400,000 bytes decoded.
const LOOKUPS_HELD_ENTRIES: usize = 1_200_000;

/// Bytes of the string before the page in each object stream of [`held_streams_file`]: 6,291,456 in all.
const LOOKUPS_HELD_PAD: usize = 0xC_0000;

/// Object streams of [`held_streams_file`], each holding one page.
const LOOKUPS_HELD_STREAMS: usize = 8;

/// Decoded limit under which [`page_lookups_keep_little`] also looks up the pages of [`held_streams_file`].
const LOOKUPS_LIMIT: u64 = 0x40_0000;

/// Most bytes looking up every page under [`LOOKUPS_LIMIT`] may leave a document holding: a quarter of the limit kept
/// and half a MiB more.
const LOOKUPS_LIMITED_BOUND: usize = 0x18_0000;

/// Pages of the larger [`flat_tree_file`] of [`page_lookups_are_bounded`].
const LOOKUP_PAGES: usize = 100;

/// Bytes looking up the pages of [`LOOKUP_PAGES`] may allocate past four times what those of a quarter as many do.
const LOOKUP_SLACK: usize = 0x10_0000;

/// Pairs of a space and a line feed after each member of [`page_members_file`]'s object stream where it decodes past
/// 1 MiB.
const MEMBER_PAD: usize = 0x4000;

/// Pairs of a space and a line feed after each member of [`page_members_file`]'s object stream where it decodes to
/// under 1 MiB.
const MEMBER_PAD_UNDER: usize = 0x2600;

/// Pages of [`page_members_file`].
const MEMBER_PAGES: usize = 20;

/// Most bytes a Gray save of one of [`MESH_FILES`] may hold at once beyond what a render of its page and a plain save
/// hold, each at its most: [`MESH_LIMIT`].
///
/// Measured on `gray-mesh-costly-limits.pdf`, a render 858,753 and a plain save 134,766.
const MESH_BOUND: usize = 0x10_0000;

/// The corpus files of [`gray_mesh_limits_within_render`] and their meshes.
///
/// A mesh of 4,096 vertices of a costly tint transform on a page of 16 pixels, and one checking which ends the save's
/// work to convert colours, beside one triangle.
const MESH_FILES: [(&str, u64); 2] = [
    ("gray-mesh-costly-limits.pdf", 1),
    ("gray-mesh-past-checks.pdf", 2),
];

/// The decoded limit [`gray_mesh_limits_within_render`] opens each of [`MESH_FILES`] under, the fuzz targets': its page
/// renders and a plain save works.
const MESH_LIMIT: u64 = 0x10_0000;

/// Progress reports, each at a step of work, a Gray save of one of [`MESH_FILES`] may make for each a render of its page
/// makes, beside one for each mesh.
const MESH_WORK: u64 = 4;

/// Object numbers the middle cross-reference stream of [`chained_xref_file`] declares free, 7 bytes each: 245,000
/// bytes, which a render keeps whole under a decoded limit of 1 MiB, within a quarter of it.
const MIDDLE: usize = 35_000;

/// A form filling by `sc` in its caller's space (ISO 32000-2:2020, 8.10.1).
const NAMED_FORM: &[u8] =
    b"<< /Type /XObject /Subtype /Form /BBox [0 0 10 10] /Length 21 >>\nstream\n1 0 0 sc 0 0 9 9 re f\nendstream";

/// Forms of [`many_names_file`] in [`gray_renamed_names_are_linear`]'s larger file.
const NAMED_FORMS: usize = 2_000;

/// RGB samples of the tint function of each space of [`twice_named_file`]: 3,000,000 bytes decoded.
const NAMED_SAMPLES: usize = 1_000_000;

/// Most bytes turning grey either larger file of [`gray_renamed_names_are_linear`] may allocate beyond four times what
/// turning grey its smaller one does.
///
/// 16 MiB (measured 591,434,768 against 4 x 148,064,321 and 61,808,316 against 4 x 24,746,914; reading the dictionary
/// for each name, 3,208,072,028 against 4 x 309,559,001).
const NAMED_SLACK: usize = 0x100_0000;

/// Separation spaces of [`twice_named_file`], each named twice.
const NAMED_SPACES: usize = 20;

/// Most bytes storing identical objects of [`near_limit_file`] once under a decoded limit of [`NEAR_LIMIT`] may hold at
/// once beyond a plain save's peak; measured 526,312.
const NEAR_BOUND: usize = 0x9_0000;

/// The decoded limit [`near_limit_file`]'s object streams each decode to 4 KiB short of.
const NEAR_LIMIT: u64 = 0x40_0000;

/// Object streams of [`near_limit_file`].
const NEAR_STREAMS: usize = 6;

/// Most bytes turning grey [`nested_operands_file`] under [`NESTED_LIMIT`] may hold at once beyond a plain save's peak.
///
/// The limit, its caches of 2 MiB and the 1 MiB of operands an operation may read before they count.
const NESTED_BOUND: usize = 0xB0_0000;

/// Forms [`nested_operands_file`] nests, within the nesting limit of 32.
const NESTED_FORMS: usize = 24;

/// The decoded limit of [`gray_nested_operands_are_counted`]: 8 MiB.
const NESTED_LIMIT: u64 = 0x80_0000;

/// Bytes of the string each form of [`nested_operands_file`] but the last holds: 960 KiB.
const NESTED_PAD: usize = 0xF_0000;

/// Most bytes applying a redaction to [`newer_long_xref_file`] may hold at once; measured 507,688.
const NEWER_LONG_XREF_BOUND: usize = 0x8_0000;

/// Most bytes subsetting the font of [`noise_font_file`] under a decoded limit of [`FONT_LIMIT`] may hold at once
/// beyond a plain save's peak; measured 4,414,379.
const NOISE_BOUND: usize = 0x44_8000;

/// Most bytes saving [`chain_file`] with its objects in object streams may hold at once beyond a plain save's peak;
/// measured 320,095.
const OBJECT_STREAMS_BOUND: usize = 0x6_B000;

/// Bytes of the comment of [`operands_file`], and empty names before its `RG`'s own operands.
const OPERANDS: usize = 0x100_0000;

/// The decoded limit [`ordered_pages_file`]'s object stream decodes to just under: 4 MiB.
const ORDERED_LIMIT: u64 = 0x40_0000;

/// Pages of [`ordered_pages_file`].
const ORDERED_PAGES: usize = 240;

/// Bytes between the starts of members of [`ordered_pages_file`]'s object stream.
const ORDERED_SPACING: usize = 0x4000;

/// Most bytes subsetting the font of [`overlap_file`] may hold at once beyond a plain save's peak; measured 2,082,073.
const OVERLAP_BOUND: usize = 0x24_0000;

/// Most bytes turning grey [`own_functions_file`] of [`OWN_SHADINGS`] under [`OWN_LIMIT`] may hold at once beyond a
/// plain save's peak: the limit and its caches of 2 MiB.
const OWN_BOUND: usize = 0x60_0000;

/// The decoded limit of [`gray_own_functions_are_bounded`]: 4 MiB.
const OWN_LIMIT: u64 = 0x40_0000;

/// Images, shadings or forms of the larger [`own_images_file`] or [`named_forms_file`] of
/// [`gray_parts_allocations_are_bounded`] and [`gray_own_images_report_progress`].
const OWN_PARTS: usize = 400;

/// Shadings of [`own_functions_file`] by reference.
const OWN_SHADINGS: usize = 2_000;

/// Content streams of the larger [`resources_file`] of [`gray_own_resources_reads_are_bounded`] and
/// [`gray_resources_allocations_are_bounded`].
const OWN_STREAMS: usize = 400;

/// Bytes of the string each of the first [`PADDED`] members of [`deep_copies_file`] holds.
const PAD: usize = 4_096;

/// Distinct graphics state parameter dictionaries of [`deep_copies_file`] before its copies.
const PADDED: usize = 300;

/// Most bytes turning grey or downsampling [`padded_members_file`] under a decoded limit of [`PADDED_LIMIT`] may hold
/// at once beyond a plain save's peak; measured 296,479 and 292,673.
const PADDED_BOUND: usize = 0x5_0000;

/// The decoded limit of saving [`padded_members_file`], 4 KiB past what its object stream decodes to.
const PADDED_LIMIT: u64 = 0x100_0000;

/// The same subsetting its font; measured 253,710.
const PADDED_SUBSET_BOUND: usize = 0x4_8000;

/// Work a Gray save may take per page beyond [`WORK_TIMES`] a render's: a page budget for its walk and one beside it.
const PAGE_WORK: u64 = 2 * (0x100_0000 + 16 * CORPUS_LIMIT);

/// Bytes [`gray_parts_allocations_are_bounded`] allows beyond four times what the smaller file allocates.
///
/// Room for the larger file's object numbers, at most a digit longer each, and buffers growing by doubling, which for
/// four times the parts allocate four times as much and at most three times their first capacity more.
const PARTS_SLACK: usize = 0x10_0000;

/// The decoded limit of [`deduplicate_path_is_limited`], less than the 80,000 bytes [`SHORT_LINKS`] numbers of 4 bytes
/// take.
const PATH_LIMIT: u64 = 0x1_0000;

/// Most bytes a Gray save of [`gray_per_use_limits_within_render`] may hold at once beyond what a render of its page
/// and a plain save hold.
///
/// 128 for each stream, four times the render's entry for it in the page's list, and 1 MiB.
const PER_USE_BOUND: usize = PER_USE_STREAMS * 128 + 0x10_0000;

/// The decoded limit of [`gray_per_use_limits_within_render`]: 64 MiB.
const PER_USE_LIMIT: u64 = 0x400_0000;

/// Distinct content streams of the one page of [`gray_per_use_limits_within_render`].
const PER_USE_STREAMS: usize = 100_000;

/// Most bytes saving the file of four object streams, each two 4 MiB predictor rows, may hold at once: the 10,592,644
/// main holds, one stream's rows at a time, and 1,990,268 bytes more.
const PREDICTED_BOUND: usize = 0xC0_0000;

/// Most bytes subsetting the font of [`privates_file`] may hold at once beyond a plain save's peak; measured
/// 2,075,314.
const PRIVATES_BOUND: usize = 0x24_0000;

/// Bytes of the charstring data of [`overlap_file`]'s font program.
const REGION: usize = 0x10_0000;

/// Most bytes turning grey [`renamed_file`] of [`RENAMED_STREAMS`] may allocate beyond four times what turning grey one
/// of a quarter as many does.
///
/// 4 MiB (measured 280,818,999 against 4 x 70,357,111; going through every stream's names for each, 472,611,815 against
/// 4 x 82,305,175).
const RENAMED_SLACK: usize = 0x40_0000;

/// Content streams of the page of [`gray_page_renames_are_linear`]'s larger file.
const RENAMED_STREAMS: usize = 2_000;

/// Most times what rendering every page reads and allocates that turning grey may read and allocate beyond a plain
/// save.
///
/// It walks each page's content and drawn resources once, as the render does, and writes what it changes. Walking every
/// entry instead reads about 56 times a render of `gray-reference-chains.pdf`.
const RENDER_TIMES: u16 = 4;

/// Bytes [`gray_resources_allocations_are_bounded`] allows beyond four times what the smaller file allocates.
///
/// Room for buffers growing by doubling with the larger file's 1,600 spaces, which a plain save of it reads and writes
/// allocating about 420,000 bytes.
const RESOURCES_SLACK: usize = 0x10_0000;

/// Most bytes storing identical objects of [`resumed_file`] once under [`RESUMED_LIMIT`] may hold at once; measured
/// 5,179,942, and 7,554,321 with its decoders held uncounted.
const RESUMED_BOUND: usize = 0x58_0000;

/// The decoded limit of [`deduplicate_resumed_streams_are_bounded`].
const RESUMED_LIMIT: u64 = 0x40_0000;

/// Members of each object stream of [`resumed_file`].
const RESUMED_MEMBERS: usize = 32;

/// Bytes of the string padding each member of [`resumed_file`].
const RESUMED_PAD: usize = 4_000;

/// Flate object streams of [`resumed_file`].
const RESUMED_STREAMS: usize = 96;

/// The bytes of a row of the PNG predictor of 65,536 columns of 32 colours of 16 bits (ISO 32000-2:2020, 7.4.4.4).
const ROW: usize = 0x40_0000;

/// Most bytes turning grey [`inline_functions_file`] of [`SAMPLED_SHADINGS`] under [`INLINE_LIMIT`] may hold at once
/// beyond a plain save's peak: the limit and its caches of 2 MiB.
const SAMPLED_BOUND: usize = 0x24_0000;

/// Shadings of the second page of [`inline_functions_file`] in [`gray_sampled_functions_are_bounded`].
const SAMPLED_SHADINGS: usize = 1_000;

/// Content streams of [`contents_file`] in [`gray_distinct_streams_reads_are_near_plain`].
const SCALED_STREAMS: usize = 2_000;

/// Most bytes turning grey [`scopes_file`] under [`SCOPES_LIMIT`] may hold at once beyond a plain save's peak: the
/// limit and its caches of 2 MiB.
const SCOPES_BOUND: usize = 0x40_0000;

/// The decoded limit of [`gray_form_scopes_are_bounded`]: 2 MiB.
const SCOPES_LIMIT: u64 = 0x20_0000;

/// Forms of [`scopes_file`].
const SCOPE_FORMS: usize = 100;

/// Spaces of the colour space dictionary the forms of [`scopes_file`] share beside its `DefaultRGB`.
const SCOPE_SPACES: usize = 2_000;

/// Entries of the cross-reference stream of the larger [`sectioned_file`] of
/// [`page_lookups_behind_long_xref_streams_are_bounded`]: 140,000 bytes decoded.
const SECTION_ENTRIES: usize = 20_000;

/// Pages of [`sectioned_file`].
const SECTION_PAGES: usize = 100;

/// Most bytes turning grey [`shaded_tints_file`] or [`nested_tints_file`] under [`SHADED_LIMIT`] may hold at once
/// beyond a plain save's peak: the limit and its caches of 2 MiB.
const SHADED_BOUND: usize = 6_097_152;

/// The decoded limit of [`gray_shaded_tints_are_bounded`] and [`gray_nested_tints_are_bounded`]: 4,000,000 bytes, which
/// either tint of [`shaded_tints_file`] or [`nested_tints_file`] fits alone but not both.
const SHADED_LIMIT: u64 = 4_000_000;

/// RGB samples of the tint function of each Separation space of [`shaded_tints_file`] and [`nested_tints_file`]:
/// 3,900,000 bytes decoded.
const SHADED_SAMPLES: usize = 1_300_000;

/// Bytes [`gray_listed_shadings_reads_are_bounded`] allows the larger file to read beyond the smaller: under a fourth
/// of the tint function, room for the larger file's longer resources read a few times.
const SHADINGS_SLACK: u64 = 0x4_0000;

/// RGB samples of the tint function of [`listed_shadings_file`]: 1,200,000 bytes stored, more than 1 MiB.
const SHADING_TINT_SAMPLES: usize = 400_000;

/// Most bytes turning grey under [`SHARED_LIMIT`] may hold at once beyond a plain save's peak: the limit and its
/// caches of 2 MiB.
const SHARED_BOUND: usize = 0x30_0000;

/// The decoded limit of [`gray_shared_contents_is_bounded`]: 1 MiB.
const SHARED_LIMIT: u64 = 0x10_0000;

/// Numbers of the array in the resources the fonts of [`shared_glyph_resources_file`] share.
const SHARED_NUMBERS: usize = 20_000;

/// Pages of the file of [`gray_shared_contents_is_bounded`], sharing one Contents array.
const SHARED_PAGES: usize = 100;

/// Content streams of the Contents array the pages of [`gray_shared_contents_is_bounded`] share.
const SHARED_STREAMS: usize = 200;

/// Type 3 fonts of [`shared_glyph_resources_file`].
const SHARING_FONTS: usize = 60;

/// Pages of [`shared_images_file`].
const SHARING_PAGES: usize = 200;

/// Most bytes downsampling the image of [`shear_tree_file`] may hold at once beyond a plain save's peak; measured
/// 3,511,307.
const SHEAR_BOUND: usize = 0x40_0000;

/// Forms of the chain of [`shear_tree_file`].
const SHEAR_LEVELS: u32 = 15;

/// Pages of [`shear_tree_file`], each drawing its chain in a matrix of its own.
const SHEAR_PAGES: usize = 4;

/// Stitching functions of the shorter chain of [`deduplicate_path_is_limited`].
const SHORT_LINKS: usize = 20_000;

/// Samples a side of the inline image of [`inline_image_file`].
const SIDE: usize = 0x1000;

/// Integers in the array of the Type 3 font of [`spaced_font_file`].
const SPACED_ARRAY: usize = 5_000;

/// Most bytes turning grey [`spaced_font_file`] under [`LEADING_LIMIT`] may hold at once beyond a plain save's peak:
/// the limit and 4 MiB, the page's object also written whole (measured 19,965,614).
const SPACED_BOUND: usize = 0x140_0000;

/// `CalRGB` spaces [`spaced_font_file`] shows its glyph in.
const SPACED_USES: usize = 1_600;

/// Most bytes turning grey [`held_spaces_file`] under [`SPACE_LIMIT`] may hold at once beyond a plain save's peak: the
/// limit and its caches of 2 MiB.
const SPACE_BOUND: usize = 0xA0_0000;

/// The decoded limit of [`gray_held_spaces_are_bounded`]: 8 MiB.
const SPACE_LIMIT: u64 = 0x80_0000;

/// Numbers of the array each colour space dictionary of [`held_spaces_file`] holds beside its space.
const SPACE_NUMBERS: usize = 30_000;

/// Pages of [`held_spaces_file`].
const SPACE_PAGES: usize = 20;

/// Distinct graphics state parameter dictionaries of [`states_file`].
const STATES: usize = 2_000;

/// Small content streams of [`deep_states_file`] after its first.
const STREAMS: usize = 500;

/// Members of the larger [`members_file`] of [`object_stream_members_reads_are_bounded`].
const STREAM_MEMBERS: usize = 40_000;

/// Forms of the smaller [`tinted_forms_file`] of [`tinted_forms_within`].
const TINTED_FORMS: usize = 100;

/// The decoded limit of [`gray_tinted_forms_near_limit_reads_are_bounded`].
///
/// 1.25 MiB, which the tint of [`LARGE_TINT_SAMPLES`] fits alone but not beside the 1 KiB charged for each use of four
/// times [`TINTED_FORMS`] forms.
const TINTED_LIMIT: u64 = 0x14_0000;

/// Most times turning grey [`tinted_forms_file`] may read its tint function.
const TINT_READS: usize = 8;

/// RGB samples of the tint function of [`tinted_forms_file`] in [`gray_tinted_forms_reads_are_bounded`]: 30,000
/// bytes stored.
const TINT_SAMPLES: usize = 10_000;

/// Pages of [`hidden_tree_file`], each drawing its own chain of forms.
const TREES: usize = 192;

/// Most bytes downsampling the images of [`hidden_tree_file`] may hold at once beyond a plain save's peak; measured
/// 259,644.
const TREE_RESOLUTION_BOUND: usize = 0x4_5000;

/// Most bytes subsetting the fonts of [`hidden_tree_file`] may hold at once beyond a plain save's peak; measured
/// 265,948.
const TREE_SUBSET_BOUND: usize = 0x4_6000;

/// Most bytes turning grey [`two_forms_file`] under [`TWO_LIMIT`] may hold at once beyond a plain save's peak: the
/// limit and its caches of 2 MiB.
const TWO_BOUND: usize = 0x8C_0000;

/// The decoded limit of [`gray_two_forms_are_bounded`]: 6.75 MiB, at which [`two_forms_file`] renders.
const TWO_LIMIT: u64 = 0x6C_0000;

/// Bytes of each string of [`two_forms_file`].
const TWO_STRING: usize = 8_000;

/// Strings the colour space dictionary of each form of [`two_forms_file`] names beside its `DefaultRGB`.
const TWO_STRINGS: usize = 200;

/// Most bytes turning grey [`glyph_resources_file`] or [`long_font_name_file`] under [`TYPE3_LIMIT`] may hold at once
/// beyond a plain save's peak: the limit and its caches of 2 MiB.
const TYPE3_BOUND: usize = 0x40_0000;

/// Forms of [`long_font_name_file`].
const TYPE3_FORMS: usize = 100;

/// Glyphs of the Type 3 font of [`glyph_resources_file`].
const TYPE3_GLYPHS: u8 = 100;

/// The decoded limit of turning grey [`glyph_resources_file`] and [`long_font_name_file`]: 2 MiB.
const TYPE3_LIMIT: u64 = 0x20_0000;

/// Bytes of the string of [`padded_resources`].
const TYPE3_PAD: usize = 0x4_0000;

/// Most times the work of rendering every page that a Gray save may take.
///
/// It walks each page's content and drawn resources once, as the render does, and converts what it changes, as
/// [`RENDER_TIMES`] allows for reads.
const WORK_TIMES: u64 = 4;

/// Entries of the cross-reference stream of [`large_xref_file`], 7 bytes each, past what a render keeps of one under a
/// decoded limit of 1 MiB, a quarter of it.
const XREF_SIZE: usize = 100_001;

/// Bytes of zeros the first Private DICT of [`privates_file`]'s font program spans.
const ZEROS: usize = 0x10_0000;

/// Where [`tinted_forms_file`] chooses the colour its forms fill in.
#[derive(Clone, Copy)]
enum Colouring {
    /// Its space and tint once, before the forms.
    Once,
    /// Its space and tint before each form.
    Space,
    /// Its space once, then a tint before each form.
    Tint,
}

/// A file's bytes, counting those read.
struct Counting {
    /// The file.
    bytes: Vec<u8>,
    /// Bytes read.
    read: Arc<AtomicU64>,
}

impl ReadAt for Counting {
    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> io::Result<usize> {
        let rest = usize::try_from(offset)
            .ok()
            .and_then(|start| self.bytes.get(start..))
            .unwrap_or_default();
        let count = rest.len().min(buffer.len());
        let none = || io::Error::other("a range");
        buffer
            .get_mut(..count)
            .ok_or_else(none)?
            .copy_from_slice(rest.get(..count).ok_or_else(none)?);
        let _previous = self.read.fetch_add(
            u64::try_from(count).map_err(io::Error::other)?,
            Ordering::Relaxed,
        );
        Ok(count)
    }

    fn size(&self) -> io::Result<u64> {
        u64::try_from(self.bytes.len()).map_err(io::Error::other)
    }
}

/// Progress noting the bytes a [`Counting`] source read between reports.
#[derive(Default)]
struct Gaps {
    /// Bytes read at the last report.
    last: AtomicU64,
    /// The most bytes read between two reports, or before the first.
    most: AtomicU64,
    /// Bytes the source read.
    read: Arc<AtomicU64>,
    /// Reports.
    reports: AtomicU64,
}

impl Progress for Gaps {
    fn update(&self, _done: u64, _total: u64) -> bool {
        let now = self.read.load(Ordering::Relaxed);
        let before = self.last.swap(now, Ordering::Relaxed);
        let _most = self
            .most
            .fetch_max(now.saturating_sub(before), Ordering::Relaxed);
        let _reports = self.reports.fetch_add(1, Ordering::Relaxed);
        true
    }
}

/// A file's bytes so far and each object's number and offset in them.
type Placed = (Vec<u8>, Vec<(usize, usize)>);

/// What the forms of [`category_holders_file`] share.
#[derive(Clone, Copy)]
enum Shared {
    /// A `Pattern` dictionary of references, after a `Shading` dictionary whose one shading stays in colour.
    Behind,
    /// As [`Self::Behind`], that `Shading` dictionary and its shading given directly in each form's resources.
    BehindOwn,
    /// A `Shading` dictionary of axial shadings given directly.
    Direct,
    /// An `XObject` dictionary of references, their `DefaultRGB` a null object.
    Unset,
}

/// A file of one page of [`ANNOTATIONS`] square annotations sharing one red appearance.
///
/// The page and its annotations are members of [`ANNOTATION_STREAMS`] Flate object streams in turn, behind a
/// cross-reference stream (ISO 32000-2:2020, 7.5.7, 7.5.8, 12.5.5).
///
/// # Errors
///
/// Never in practice: on a number out of range.
fn annotated_file() -> Made<Vec<u8>> {
    let containers = ANNOTATIONS.saturating_add(6);
    let mut annots = String::new();
    let mut annotations = Vec::new();
    for (left, number) in (0_usize..).zip(6..containers) {
        write!(annots, " {number} 0 R")?;
        annotations.push((
            number,
            format!(
                "<< /Type /Annot /Subtype /Square /Rect [{left} 0 {} 1] /AP << /N 5 0 R >> >>",
                left.saturating_add(1)
            ),
        ));
    }
    let page = format!(
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 300] /Contents 4 0 R /Annots [{annots} ] >>"
    );
    // Each stream's members, offsets and texts.
    let mut streams = vec![(0_u16, String::new(), String::new()); ANNOTATION_STREAMS];
    let mut packed = Vec::new();
    for (index, (number, member)) in iter::once((3, page)).chain(annotations).enumerate() {
        let at = index.checked_rem(ANNOTATION_STREAMS).ok_or("a stream")?;
        let stream = streams.get_mut(at).ok_or("a stream")?;
        write!(stream.1, "{number} {} ", stream.2.len())?;
        writeln!(stream.2, "{member}")?;
        packed.push((number, containers.saturating_add(at), stream.0));
        stream.0 = stream.0.saturating_add(1);
    }
    let content = "0 0 1 rg 10 10 80 80 re f";
    let form = "1 0 0 rg 0 0 1 1 re f";
    let mut plain = vec![
        (1_u32, b"<< /Type /Catalog /Pages 2 0 R >>".to_vec()),
        (2, b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec()),
        (
            4,
            format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()).into_bytes(),
        ),
        (
            5,
            format!(
                "<< /Type /XObject /Subtype /Form /BBox [0 0 1 1] /Length {} >>\nstream\n{form}\nendstream",
                form.len()
            )
            .into_bytes(),
        ),
    ];
    for (number, (count, offsets, texts)) in (containers..).zip(streams) {
        let data = zlib(format!("{offsets}{texts}").as_bytes())?;
        plain.push((
            u32::try_from(number)?,
            [
                format!(
                    "<< /Type /ObjStm /N {count} /First {} /Filter /FlateDecode /Length {} >>\nstream\n",
                    offsets.len(),
                    data.len()
                )
                .as_bytes(),
                &data,
                b"\nendstream",
            ]
            .concat(),
        ));
    }
    cross_referenced(
        plain,
        &packed,
        containers
            .saturating_add(ANNOTATION_STREAMS)
            .saturating_add(1),
    )
}

/// A file of one empty page whose catalog names an array and a dictionary holding one directly, each of
/// [`ARRAY_NUMBERS`] numbers (ISO 32000-2:2020, 7.3.6, 7.3.7).
fn arrays_file() -> Vec<u8> {
    let numbers = " 123".repeat(ARRAY_NUMBERS);
    pdf::file(
        "2.0",
        "\r\n",
        &[
            b"<< /Type /Catalog /Pages 2 0 R /Big 4 0 R /Held 5 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] >>".to_vec(),
            format!("[{numbers}]").into_bytes(),
            format!("<< /Junk [{numbers}] >>").into_bytes(),
        ],
    )
}

/// An axial shading in the colour space of object `space`, from tint 0 to 1 (ISO 32000-2:2020, 8.7.4.5.3).
fn axial(space: usize) -> String {
    format!(
        "<< /ShadingType 2 /ColorSpace {space} 0 R /Coords [0 0 50 0] /Function << /FunctionType 2 /Domain [0 1] /C0 [0] \
         /C1 [1] /N 1 >> >>"
    )
}

/// Asserts that saving the file `made` with `options` succeeds holding no more than `bound` bytes at once beyond what a
/// plain save holds, both dropping their output.
///
/// # Panics
///
/// If `made` or a save fails, or the optimized peak is 0 or more than `bound` past the plain one.
fn beyond_plain_within(made: Made<Vec<u8>>, options: &SaveOptions, bound: usize) {
    let found = made.map_err(|error| error.to_string()).map(|file| {
        (
            saved_peak(file.clone(), &SaveOptions::default(), dropped),
            saved_peak(file, options, dropped),
        )
    });
    assert!(
        matches!(&found, Ok(((Ok(()), _), (Ok(()), _)))),
        "outcome {found:?}"
    );
    let (plain, optimized) = found.map_or((0, 0), |((_, before), (_, after))| (before, after));
    assert!(
        (1..=plain.saturating_add(bound)).contains(&optimized),
        "peaks {plain} bytes plain, {optimized} optimized"
    );
}

/// A file of one page that draws an image of one RGB pixel and lists `holders` forms it never draws.
///
/// Each has resources of its own naming a `DefaultRGB`, of a `CalRGB` space or a null object, and sharing one indirect
/// dictionary of `holders` entries, as `shared` tells (ISO 32000-2:2020, 7.3.9, 7.3.10, 7.8.3, 8.6.5.6, 8.7.4.3,
/// 8.10.1).
///
/// # Errors
///
/// Never: writing to a `String` does not fail.
fn category_holders_file(holders: usize, shared: Shared) -> Made<Vec<u8>> {
    let (mut forms, mut listed) = (String::new(), String::new());
    for (index, number) in (0..holders).zip(11_usize..) {
        write!(forms, " /F{index} {number} 0 R")?;
        match shared {
            Shared::Behind | Shared::BehindOwn | Shared::Unset => {
                write!(listed, " /A{index} 7 0 R")?;
            }
            Shared::Direct => write!(
                listed,
                " /A{index} << /ShadingType 2 /ColorSpace /DeviceRGB /Coords [0 0 1 0] /Function 10 0 R >>"
            )?,
        }
    }
    let calibrated = "[/CalRGB << /WhitePoint [0.9505 1 1.089] /Gamma [2.2 2.2 2.2] >>]";
    let coloured = "<< /ShadingType 2 /ColorSpace /DeviceRGB /Coords [0 0 1 0] /Function 10 0 R /Background [0.5] >>";
    let own = format!("/Shading << /S0 {coloured} >> /Pattern 5 0 R");
    let (space, category) = match shared {
        Shared::Behind => (calibrated, "/Shading 8 0 R /Pattern 5 0 R"),
        Shared::BehindOwn => (calibrated, own.as_str()),
        Shared::Direct => (calibrated, "/Shading 5 0 R"),
        Shared::Unset => ("null", "/XObject 5 0 R"),
    };
    let content = "q 50 0 0 50 0 0 cm /Im Do Q";
    let mut bodies = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R /Resources << /XObject << /Im 7 0 R\
             {forms} >> >> >>"
        )
        .into_bytes(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()).into_bytes(),
        format!("<<{listed} >>").into_bytes(),
        space.as_bytes().to_vec(),
        b"<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Length 3 >>\n\
          stream\n\x80\x40\xC0\nendstream"
            .to_vec(),
        b"<< /S0 9 0 R >>".to_vec(),
        coloured.as_bytes().to_vec(),
        b"<< /FunctionType 2 /Domain [0 1] /C0 [1 0 0] /C1 [0 0 1] /N 1 >>".to_vec(),
    ];
    bodies.extend(iter::repeat_n(
        format!(
            "<< /Type /XObject /Subtype /Form /BBox [0 0 1 1] /Resources << /ColorSpace << /DefaultRGB 6 0 R >> \
             {category} >> /Length 0 >>\nstream\n\nendstream"
        )
        .into_bytes(),
        holders,
    ));
    Ok(pdf::file("2.0", "\r\n", &bodies))
}

/// A file of one page showing `text` in a Type 1 font `name` of the codes `codes` spans, whose CFF program, deflated,
/// is `data` (ISO 32000-2:2020, 9.6.2.1, 9.9).
fn cff_file(name: &str, codes: (u8, u8), text: &str, data: &[u8]) -> Vec<u8> {
    let (first, last) = codes;
    let widths = vec!["500"; usize::from(last.saturating_sub(first)).saturating_add(1)].join(" ");
    let content = format!("BT /F1 1 Tf 10 10 Td ({text}) Tj ET");
    pdf::file("2.0", "\r\n", &[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>"
            .to_vec(),
        format!(
            "<< /Type /Font /Subtype /Type1 /BaseFont /{name} /FirstChar {first} /LastChar {last} /Widths [{widths}] \
             /FontDescriptor 6 0 R >>"
        )
        .into_bytes(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()).into_bytes(),
        format!(
            "<< /Type /FontDescriptor /FontName /{name} /Flags 32 /FontBBox [0 0 1000 1000] /ItalicAngle 0 /Ascent 800 \
             /Descent 0 /CapHeight 800 /StemV 80 /FontFile3 7 0 R >>"
        )
        .into_bytes(),
        [
            format!(
                "<< /Subtype /Type1C /Filter /FlateDecode /Length {} >>\nstream\n",
                data.len()
            )
            .as_bytes(),
            data,
            b"\nendstream",
        ]
        .concat(),
    ])
}

/// A file of one page whose shading's function, object 6, is a chain of `links` stitching functions, each but the last
/// of one function, the next (ISO 32000-2:2020, 7.10.4, 8.7.4.5.3).
fn chain_file(links: usize) -> Vec<u8> {
    let content = "/S sh";
    let mut bodies = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 10 10] /Resources << /Shading << /S 5 0 R >> >> /Contents 4 0 R >>"
            .to_vec(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()).into_bytes(),
        b"<< /ShadingType 2 /ColorSpace /DeviceGray /Coords [0 0 10 0] /Function 6 0 R >>".to_vec(),
    ];
    for next in (7_usize..).take(links.saturating_sub(1)) {
        bodies.push(
            format!("<< /FunctionType 3 /Domain [0 1] /Functions [{next} 0 R] /Bounds [] /Encode [0 1] >>")
                .into_bytes(),
        );
    }
    bodies.push(b"<< /FunctionType 2 /Domain [0 1] /C0 [0] /C1 [1] /N 1 >>".to_vec());
    pdf::file("2.0", "\r\n", &bodies)
}

/// A file of one page whose `XObject` dictionary names one form `A` and by `names` - 1 more names, each a dot longer,
/// drawing it by each in `DeviceRGB`, then in a `CalRGB` space (ISO 32000-2:2020, 7.8.3, 8.10.1).
///
/// # Errors
///
/// Never: writing to a `String` does not fail.
fn chained_names_file(names: usize) -> Made<Vec<u8>> {
    let (mut listed, mut content) = (String::new(), String::new());
    for dots in 0..names {
        let name = format!("/A{}", ".".repeat(dots));
        write!(listed, "{name} 5 0 R ")?;
        writeln!(content, "/DeviceRGB cs {name} Do /CS0 cs {name} Do")?;
    }
    Ok(pdf::file(
        "2.0",
        "\r\n",
        &[
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 100 100] >>".to_vec(),
            named_page(&listed),
            format!(
                "<< /Length {} >>\nstream\n{content}\nendstream",
                content.len()
            )
            .into_bytes(),
            NAMED_FORM.to_vec(),
        ],
    ))
}

/// [`linked_page`] with its annotations from 10 + [`MIDDLE`] on, behind three unfiltered cross-reference streams.
///
/// The newest of objects 0 to 9, the one before of [`MIDDLE`] free ones, the first of [`XREF_SIZE`] holding the
/// annotations (ISO 32000-2:2020, 7.5.8).
///
/// # Errors
///
/// If an offset passes `u32::MAX`.
fn chained_xref_file() -> Made<Vec<u8>> {
    let first = MIDDLE.saturating_add(10);
    let size = first.saturating_add(XREF_SIZE);
    let (mut file, used) = linked_page(first)?;
    let oldest = xref_section(&mut file, (4, first, XREF_SIZE, size), &used, None)?;
    let middle = xref_section(&mut file, (5, 10, MIDDLE, size), &used, Some(oldest))?;
    let newest = xref_section(&mut file, (6, 0, 10, size), &used, Some(middle))?;
    file.extend_from_slice(format!("startxref\n{newest}\n%%EOF\n").as_bytes());
    Ok(file)
}

/// A file of one page whose `XObject` dictionary holds a form `Fm` and `keys` names `Fm.0` and up to `keys` - 1 dots
/// after it.
///
/// It draws the form in `DeviceRGB`, then `draws` times in a `CalRGB` space (ISO 32000-2:2020, 7.8.3, 8.10.1).
///
/// # Errors
///
/// Never: writing to a `String` does not fail.
fn clashing_names_file(keys: usize, draws: usize) -> Made<Vec<u8>> {
    let mut listed = String::from("/Fm 5 0 R ");
    for dots in 0..keys {
        write!(listed, "/Fm.0{} 1 ", ".".repeat(dots))?;
    }
    let content = format!("/DeviceRGB cs /Fm Do\n{}", "/CS0 cs /Fm Do\n".repeat(draws));
    Ok(pdf::file(
        "2.0",
        "\r\n",
        &[
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 100 100] >>".to_vec(),
            named_page(&listed),
            format!(
                "<< /Length {} >>\nstream\n{content}\nendstream",
                content.len()
            )
            .into_bytes(),
            NAMED_FORM.to_vec(),
        ],
    ))
}

/// A file of [`COMPETING_PAGES`] pages, each filling in the Separation space its own resources name by one content
/// stream they share.
///
/// Its pages are members of one Flate object stream and their resources of another, each its members first, then pairs
/// of a space and a line feed to 9/16 of [`COMPETING_LIMIT`] bytes decoded, behind a cross-reference stream
/// (ISO 32000-2:2020, 7.5.7, 7.5.8, 8.6.6.4).
///
/// # Errors
///
/// Never in practice: on a number out of range.
fn competing_file() -> Made<Vec<u8>> {
    let decoded = usize::try_from(COMPETING_LIMIT)?
        .saturating_mul(9)
        .checked_div(16)
        .ok_or("a size")?;
    let content = "/CS0 cs 0.5 scn 10 10 80 80 re f";
    let resources = COMPETING_PAGES.saturating_add(5);
    let other = resources.saturating_add(COMPETING_PAGES);
    let mut kids = String::new();
    let (mut pages, mut owns) = (Vec::new(), Vec::new());
    for (index, (page, own)) in (5..resources).zip(resources..).enumerate() {
        write!(kids, " {page} 0 R")?;
        pages.push((
            page,
            format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources {own} 0 R /Contents 4 0 R >>"),
        ));
        owns.push((
            own,
            format!(
                "<< /ColorSpace << /CS0 [/Separation /S{index} /DeviceRGB << /FunctionType 2 /Domain [0 1] /C0 [1 1 1] \
                 /C1 [1 0 0] /N 1 >>] >> >>"
            ),
        ));
    }
    let mut packed = Vec::new();
    for (container, members) in [(3, &pages), (other, &owns)] {
        for (index, member) in (0_u16..).zip(members) {
            packed.push((member.0, container, index));
        }
    }
    cross_referenced(
        vec![
            (1_u32, b"<< /Type /Catalog /Pages 2 0 R >>".to_vec()),
            (
                2,
                format!("<< /Type /Pages /Kids [{kids} ] /Count {COMPETING_PAGES} >>").into_bytes(),
            ),
            (3, padded_stream(&pages, decoded, b" \n")?),
            (
                4,
                format!(
                    "<< /Length {} >>\nstream\n{content}\nendstream",
                    content.len()
                )
                .into_bytes(),
            ),
            (
                u32::try_from(other)?,
                padded_stream(&owns, decoded, b" \n")?,
            ),
        ],
        &packed,
        other.saturating_add(2),
    )
}

/// An object stream of objects `first` and `first` + 1, the second in its second row, behind a Flate stage with the
/// predictor of [`ROW`]s (ISO 32000-2:2020, 7.4.4.4, 7.5.7).
///
/// # Errors
///
/// Never in practice: on a number out of range.
fn container(first: u32) -> Made<Vec<u8>> {
    let start = 64;
    let at = ROW.saturating_add(100).saturating_sub(start);
    let mut text = vec![b' '; ROW.saturating_mul(2)];
    let mut put = |offset: usize, bytes: &[u8]| -> Made<()> {
        text.get_mut(offset..offset.saturating_add(bytes.len()))
            .ok_or("a place")?
            .copy_from_slice(bytes);
        Ok(())
    };
    put(
        0,
        format!("{first} 0 {} {at}\n", first.saturating_add(1)).as_bytes(),
    )?;
    put(start, b"(m0aa)")?;
    put(start.saturating_add(at), b"(m1bb)")?;
    // Each row's filter type, None (PNG, 9.2).
    let mut rows = Vec::new();
    for row in text.chunks(ROW) {
        rows.push(0);
        rows.extend_from_slice(row);
    }
    let data = zlib(&rows)?;
    Ok([
        format!(
            "<< /Type /ObjStm /N 2 /First {start} /Length {} /Filter /FlateDecode /DecodeParms << /Predictor 12 \
             /Columns 65536 /Colors 32 /BitsPerComponent 16 >> >>\nstream\n",
            data.len()
        )
        .as_bytes(),
        &data,
        b"\nendstream",
    ]
    .concat())
}

/// A file of `pages` pages sharing one indirect Contents array of `streams` distinct content streams, each filling a
/// square in RGB (ISO 32000-2:2020, 7.7.3.3, 7.8.2).
///
/// # Errors
///
/// Never: writing to a `String` does not fail.
fn contents_file(pages: usize, streams: usize) -> Made<Vec<u8>> {
    let first = pages.saturating_add(4);
    let mut kids = String::new();
    for page in 4..first {
        write!(kids, " {page} 0 R")?;
    }
    let mut references = String::new();
    for stream in (first..).take(streams) {
        write!(references, " {stream} 0 R")?;
    }
    let mut bodies = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        format!(
            "<< /Type /Pages /Kids [{kids} ] /Count {pages} /MediaBox [0 0 100 100] /Resources << >> >>"
        )
        .into_bytes(),
        format!("[{references} ]").into_bytes(),
    ];
    bodies.extend(iter::repeat_n(
        b"<< /Type /Page /Parent 2 0 R /Contents 3 0 R >>".to_vec(),
        pages,
    ));
    for index in 0..streams {
        let content = format!("1 0 0 rg {index} 0 1 1 re f");
        bodies.push(
            format!(
                "<< /Length {} >>\nstream\n{content}\nendstream",
                content.len()
            )
            .into_bytes(),
        );
    }
    Ok(pdf::file("2.0", "\r\n", &bodies))
}

/// A PDF 1.7 file of `plain` objects, by number, and `packed` ones, by number, object stream and index, behind a
/// cross-reference stream, the last of `size` objects, naming catalog 1 (ISO 32000-2:2020, 7.5.8).
///
/// # Errors
///
/// If an object number is not below `size`, or an offset or container passes `u32::MAX`.
fn cross_referenced(
    plain: Vec<(u32, Vec<u8>)>,
    packed: &[(usize, usize, u16)],
    size: usize,
) -> Made<Vec<u8>> {
    let mut file = b"%PDF-1.7\n".to_vec();
    // Each entry: type, offset or container, generation or index (7.5.8.3).
    let mut rows = vec![[0_u8; 7]; size];
    let entry = |kind: u8, field: usize, index: u16| -> Made<[u8; 7]> {
        let value = u32::try_from(field)?;
        let byte = |shift: u32| u8::try_from(value.wrapping_shr(shift) & 0xFF);
        Ok([
            kind,
            byte(24)?,
            byte(16)?,
            byte(8)?,
            byte(0)?,
            u8::try_from(index.wrapping_shr(8))?,
            u8::try_from(index & 0xFF)?,
        ])
    };
    for (number, body) in plain {
        *rows.get_mut(usize::try_from(number)?).ok_or("an entry")? = entry(1, file.len(), 0)?;
        file.extend_from_slice(format!("{number} 0 obj\n").as_bytes());
        file.extend(body);
        file.extend_from_slice(b"\nendobj\n");
    }
    for &(number, container, index) in packed {
        *rows.get_mut(number).ok_or("an entry")? = entry(2, container, index)?;
    }
    let start = file.len();
    *rows.get_mut(size.saturating_sub(1)).ok_or("an entry")? = entry(1, start, 0)?;
    let table = rows.concat();
    file.extend_from_slice(
        format!(
            "{} 0 obj\n<< /Type /XRef /Size {size} /W [1 4 2] /Root 1 0 R /Length {} >>\nstream\n",
            size.saturating_sub(1),
            table.len()
        )
        .as_bytes(),
    );
    file.extend(table);
    file.extend_from_slice(format!("\nendstream\nendobj\nstartxref\n{start}\n%%EOF\n").as_bytes());
    Ok(file)
}

/// Turning grey [`deep_tree_file`] with its object stream's checksum broken reads at most twice the bytes it reads
/// intact.
///
/// The members before the damage are read from what was decoded, not decoded again for each (ISO 32000-2:2020, 7.5.7).
///
/// # Panics
///
/// If a file cannot be made or saved, or the damaged one reads more than twice the bytes of the intact one.
#[test]
fn damaged_object_stream_reads_are_bounded() {
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    let found = deep_tree_file(false)
        .and_then(|intact| {
            let damaged = deep_tree_file(true)?;
            Ok((
                save_reads(&intact, None, &options)?,
                save_reads(&damaged, None, &options)?,
            ))
        })
        .map_err(|error| error.to_string());
    assert!(
        matches!(found, Ok((intact, damaged)) if (1..=intact.saturating_mul(2)).contains(&damaged)),
        "bytes read {found:?}"
    );
}

/// Storing identical objects once in [`chain_file`], whose [`LINKS`] functions each refer to the next, holds no more
/// than [`CHAIN_BOUND`] beyond what a plain save holds (ISO 32000-2:2020, 7.3.10, 7.10.4).
#[test]
fn deduplicate_chain_is_bounded() {
    beyond_plain_within(
        Ok(chain_file(LINKS)),
        &optimized(Optimization::Deduplicate),
        CHAIN_BOUND,
    );
}

/// Storing identical objects once in [`competing_file`] reads no more than a plain save does and twice the file.
///
/// Its pages and their resources, read in turn, are members of two object streams each decoding past half its decoded
/// limit (ISO 32000-2:2020, 7.5.7).
///
/// # Panics
///
/// If the file cannot be made or saved, or the deduplicated save reads more than a plain one and twice the file.
#[test]
fn deduplicate_competing_reads_are_bounded() {
    let found = competing_file()
        .and_then(|file| {
            Ok((
                u64::try_from(file.len())?,
                save_reads(&file, Some(COMPETING_LIMIT), &SaveOptions::default())?,
                save_reads(
                    &file,
                    Some(COMPETING_LIMIT),
                    &optimized(Optimization::Deduplicate),
                )?,
            ))
        })
        .map_err(|error| error.to_string());
    assert!(
        matches!(
            found,
            Ok((length, plain, deduplicated))
                if (1..=plain.saturating_add(length.saturating_mul(2))).contains(&deduplicated)
        ),
        "length, bytes read plain and deduplicated {found:?}"
    );
}

/// Storing identical objects once reads [`deep_copies_file`] with at most twice the bytes a plain save reads.
///
/// Its object stream decodes past 1 MiB and its copies past that are each compared with one behind them
/// (ISO 32000-2:2020, 7.5.7).
#[test]
fn deduplicate_deep_copies_reads_are_bounded() {
    deduplicate_reads_within(deep_copies_file());
}

/// Storing identical objects once in [`near_limit_file`] holds no more than [`NEAR_BOUND`] beyond what a plain save
/// holds.
///
/// Its [`NEAR_STREAMS`] object streams each decode to just under its decoded limit of [`NEAR_LIMIT`] (ISO 32000-2:2020,
/// 7.5.7).
#[test]
fn deduplicate_near_limit_is_bounded() {
    limited_within(
        near_limit_file(),
        NEAR_LIMIT,
        &optimized(Optimization::Deduplicate),
        NEAR_BOUND,
        Ok(()),
    );
}

/// Storing identical objects once in [`chain_file`] of [`SHORT_LINKS`] functions, each referring to the next, fails
/// with [`ErrorCode::LimitExceeded`] under a decoded limit of [`PATH_LIMIT`].
///
/// The path of objects it walks passes that limit, where a plain save succeeds (ISO 32000-2:2020, 7.3.10, 7.10.4).
///
/// # Panics
///
/// Unless the plain save succeeds and the deduplicated one fails with [`ErrorCode::LimitExceeded`].
#[test]
fn deduplicate_path_is_limited() {
    let mut options = SaveOptions::default();
    options.optimizations = vec![Optimization::Deduplicate];
    let found = Made::Ok(chain_file(SHORT_LINKS))
        .map_err(|error| error.to_string())
        .map(|file| {
            (
                limited_save(&file, &SaveOptions::default()).map_err(|error| error.code()),
                limited_save(&file, &options).map_err(|error| error.code()),
            )
        });
    assert!(
        matches!(found, Ok((Ok(()), Err(ErrorCode::LimitExceeded)))),
        "outcome {found:?}"
    );
}

/// Storing identical objects once reads the [`STATES`] members of [`states_file`]'s object stream with at most twice
/// the bytes a plain save reads (ISO 32000-2:2020, 7.5.7).
#[test]
fn deduplicate_reads_are_bounded() {
    deduplicate_reads_within(states_file());
}

/// Asserts that storing identical objects of the file `made` once reads at most twice the bytes a plain save reads.
///
/// # Panics
///
/// If `made` or a save fails, or the deduplicated save reads more than twice the bytes of the plain one.
fn deduplicate_reads_within(made: Made<Vec<u8>>) {
    let found = made
        .and_then(|file| {
            Ok((
                save_reads(&file, None, &SaveOptions::default())?,
                save_reads(&file, None, &optimized(Optimization::Deduplicate))?,
            ))
        })
        .map_err(|error| error.to_string());
    assert!(
        matches!(found, Ok((plain, deduplicated)) if (1..=plain.saturating_mul(2)).contains(&deduplicated)),
        "bytes read {found:?}"
    );
}

/// Storing identical objects once in [`resumed_file`] under a decoded limit of [`RESUMED_LIMIT`], each object stream
/// kept in part with its decoder held, holds no more than [`RESUMED_BOUND`].
///
/// The decoders held count against the limit (ISO 32000-2:2020, 7.5.7).
///
/// # Panics
///
/// If the file cannot be made or saved, or the peak is 0 or past [`RESUMED_BOUND`].
#[test]
fn deduplicate_resumed_streams_are_bounded() {
    let found = resumed_file()
        .map_err(|error| error.to_string())
        .map(|file| limited_peak(file, RESUMED_LIMIT, &optimized(Optimization::Deduplicate)));
    assert!(matches!(&found, Ok((Ok(()), _))), "outcome {found:?}");
    let top = found.map_or(0, |(_, bytes)| bytes);
    assert!((1..=RESUMED_BOUND).contains(&top), "peak {top} bytes");
}

/// A file of one page whose resources name [`PADDED`] distinct graphics state parameter dictionaries, each holding a
/// string of [`PAD`] bytes, then [`COPIES`] alike, in [`packed_states`].
///
/// Its object stream decodes past 1 MiB, the first copy past it, each other compared with that one, behind it
/// (ISO 32000-2:2020, 7.3.4.2, 8.4.5).
///
/// # Errors
///
/// Never in practice: on a number out of range.
fn deep_copies_file() -> Made<Vec<u8>> {
    let pad = "a".repeat(PAD);
    let mut members: Vec<String> = (0..PADDED)
        .map(|index| format!("<< /Type /ExtGState /LW {index} /Pad ({pad}) >>"))
        .collect();
    members.extend(iter::repeat_n(
        String::from("<< /Type /ExtGState /LW 0.5 >>"),
        COPIES,
    ));
    packed_states(&members)
}

/// A file of one page whose first content stream sets an RGB colour and saves [`DEPTH`] graphics states.
///
/// Then come [`STREAMS`] content streams of a comment each, then one restoring the states and filling
/// (ISO 32000-2:2020, 7.8.2, 8.4.2).
fn deep_states_file() -> Vec<u8> {
    let mut streams = vec![format!("0.2 0.4 0.6 rg {}", "q ".repeat(DEPTH))];
    streams.extend((0..STREAMS).map(|index| format!("% {index}\n")));
    streams.push(format!("{}0 0 10 10 re f", "Q ".repeat(DEPTH)));
    let contents = (4_usize..)
        .take(streams.len())
        .map(|number| format!("{number} 0 R"))
        .collect::<Vec<_>>()
        .join(" ");
    let mut bodies = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
        format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents [{contents}] >>"),
    ];
    bodies.extend(
        streams
            .into_iter()
            .map(|data| format!("<< /Length {} >>\nstream\n{data}\nendstream", data.len())),
    );
    pdf::file(
        "2.0",
        "\r\n",
        &bodies
            .into_iter()
            .map(String::into_bytes)
            .collect::<Vec<_>>(),
    )
}

/// A file whose one page is under [`LEVELS`] page tree nodes, all members of one Flate object stream.
///
/// Its Adler-32 after 16 KiB of spaces is broken where `damaged` (ISO 32000-2:2020, 7.5.7, 7.7.3.2; RFC 1950, 2.2).
///
/// # Errors
///
/// Never in practice: on a number out of range.
fn deep_tree_file(damaged: bool) -> Made<Vec<u8>> {
    let mut offsets = String::new();
    let mut texts = String::new();
    let mut packed = Vec::new();
    for (index, number) in (5_usize..).take(LEVELS.saturating_add(1)).enumerate() {
        write!(offsets, "{number} {} ", texts.len())?;
        let parent = number.saturating_sub(1).max(2);
        if index < LEVELS {
            let kid = number.saturating_add(1);
            writeln!(
                texts,
                "<< /Type /Pages /Parent {parent} 0 R /Kids [{kid} 0 R] /Count 1 >>"
            )?;
        } else {
            writeln!(
                texts,
                "<< /Type /Page /Parent {parent} 0 R /MediaBox [0 0 10 10] >>"
            )?;
        }
        packed.push((number, 4, u16::try_from(index)?));
    }
    // Spaces after the members, so that reading them stops short of the checksum.
    let spaces = " ".repeat(0x4000);
    let mut data = zlib(format!("{offsets}{texts}{spaces}").as_bytes())?;
    if damaged {
        let last = data.last_mut().ok_or("Adler-32")?;
        *last ^= 1;
    }
    let container = [
        format!(
            "<< /Type /ObjStm /N {} /First {} /Filter /FlateDecode /Length {} >>\nstream\n",
            packed.len(),
            offsets.len(),
            data.len()
        )
        .as_bytes(),
        &data,
        b"\nendstream",
    ]
    .concat();
    cross_referenced(
        vec![
            (1, b"<< /Type /Catalog /Pages 2 0 R >>".to_vec()),
            (2, b"<< /Type /Pages /Kids [5 0 R] /Count 1 >>".to_vec()),
            (4, container),
        ],
        &packed,
        packed.len().saturating_add(6),
    )
}

/// A file of one page whose resources name directly a colour space dictionary of a `DefaultRGB` of a `CalRGB` space and
/// [`DIRECT_ARRAYS`] arrays of [`DIRECT_NUMBERS`] numbers.
///
/// They list an image of one RGB pixel, which it draws (ISO 32000-2:2020, 7.8.3, 8.6.5.6, 8.9.5).
///
/// # Errors
///
/// Never: writing to a `String` does not fail.
fn direct_spaces_file() -> Made<Vec<u8>> {
    let numbers = vec!["1"; DIRECT_NUMBERS].join(" ");
    let mut spaces = String::from("<< /DefaultRGB [/CalRGB << /WhitePoint [0.9505 1 1.089] >>]");
    for index in 0..DIRECT_ARRAYS {
        write!(spaces, " /X{index} [{numbers}]")?;
    }
    let content = "q 50 0 0 50 50 0 cm /Im Do Q";
    Ok(pdf::file("2.0", "\r\n", &[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R /Resources 5 0 R >>".to_vec(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()).into_bytes(),
        format!("<< /ColorSpace {spaces} >> /XObject << /Im 6 0 R >> >>").into_bytes(),
        b"<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Length 3 >>\n\
          stream\n\x80\x40\xC0\nendstream"
            .to_vec(),
    ]))
}

/// Downsampling the images of [`hidden_tree_file`], whose hidden forms each draw the next twice, holds no more than
/// [`TREE_RESOLUTION_BOUND`] beyond what a plain save holds (ISO 32000-2:2020, 8.10.1, 8.11.3.2).
#[test]
fn downsample_hidden_trees_is_bounded() {
    let mut options = SaveOptions::default();
    options.image_resolution = Some(72);
    beyond_plain_within(Ok(hidden_tree_file()), &options, TREE_RESOLUTION_BOUND);
}

/// Downsampling the image of [`padded_members_file`] holds no more than [`PADDED_BOUND`] beyond what a plain save
/// holds.
///
/// Its object stream decodes past its members to near its decoded limit (ISO 32000-2:2020, 7.5.7, 8.9.5).
#[test]
fn downsample_padded_members_are_bounded() {
    let mut options = SaveOptions::default();
    options.image_resolution = Some(72);
    limited_within(
        padded_members_file(),
        PADDED_LIMIT,
        &options,
        PADDED_BOUND,
        Ok(()),
    );
}

/// Downsampling the images of [`page_members_file`] reads no more than a plain save does and twice the file.
///
/// Its pages and their resources are members of one object stream (ISO 32000-2:2020, 7.5.7, 8.9.5).
#[test]
fn downsample_page_members_reads_are_bounded() {
    let mut options = SaveOptions::default();
    options.image_resolution = Some(72);
    page_members_reads_within(&options);
}

/// Downsampling the images of the part of a page split from [`annotated_file`] reads at most twice the bytes a plain
/// save of it reads (ISO 32000-2:2020, 7.5.7, 8.9.5).
#[test]
fn downsample_part_reads_are_bounded() {
    let mut options = SaveOptions::default();
    options.image_resolution = Some(72);
    part_reads_within(&options);
}

/// Downsampling the image of [`shear_tree_file`] holds no more than [`SHEAR_BOUND`] beyond what a plain save holds.
///
/// The image is drawn in as many matrices as its chains have ways down (ISO 32000-2:2020, 8.3.4, 8.9.5.1, 8.10.1).
#[test]
fn downsample_shear_trees_is_bounded() {
    let mut options = SaveOptions::default();
    options.image_resolution = Some(72);
    beyond_plain_within(shear_tree_file(), &options, SHEAR_BOUND);
}

/// A file of `pages` pages, each painting in one 1 x 1 clip [`DRAWN_SHADINGS`] axial shadings its resources name by
/// reference, each of an exponential function of its own given directly.
///
/// In `DeviceGray` or, with `calibrated`, in `DeviceRGB` under a `DefaultRGB` of a `CalRGB` space (ISO 32000-2:2020,
/// 7.10.3, 8.6.5.6, 8.7.4.5.3).
///
/// # Errors
///
/// If a shading's index passes `u16::MAX`.
fn drawn_shadings_file(pages: usize, calibrated: bool) -> Made<Vec<u8>> {
    let calibration = if calibrated {
        "/ColorSpace << /DefaultRGB [/CalRGB << /WhitePoint [0.9505 1 1.089] /Gamma [2.2 2.2 2.2] >>] >> "
    } else {
        ""
    };
    let stride = DRAWN_SHADINGS.saturating_add(2);
    let kids: Vec<String> = (0..pages)
        .map(|page| format!("{} 0 R", page.saturating_mul(stride).saturating_add(3)))
        .collect();
    let mut bodies = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        format!(
            "<< /Type /Pages /Kids [{}] /Count {pages} >>",
            kids.join(" ")
        )
        .into_bytes(),
    ];
    for page in 0..pages {
        let number = bodies.len().saturating_add(1);
        let (mut listed, mut content) = (String::new(), String::from("0 0 1 1 re W n"));
        let mut shadings = Vec::new();
        for (index, own) in (0..DRAWN_SHADINGS).zip(number.saturating_add(2)..) {
            write!(listed, "/S{index} {own} 0 R")?;
            write!(content, " /S{index} sh")?;
            let wide = u16::try_from(page.saturating_mul(DRAWN_SHADINGS).saturating_add(index))?;
            let (first, second) = (wide.wrapping_mul(0x9E37), wide.wrapping_mul(0x61C9));
            shadings.push(
                if calibrated {
                    format!(
                        "<</ShadingType 2/ColorSpace/DeviceRGB/Coords[0 0 1 0]/Function<</FunctionType 2/Domain[0 1]\
                         /C0[1 0 0]/C1[0.{first:05} 0.{second:05} 0.5]/N 1>>>>"
                    )
                } else {
                    format!(
                        "<</ShadingType 2/ColorSpace/DeviceGray/Coords[0 0 1 0]/Function<</FunctionType 2/Domain[0 1]\
                         /C0[1]/C1[0.{first:05}]/N 1>>>>"
                    )
                }
                .into_bytes(),
            );
        }
        bodies.push(
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 1 1] /Contents {} 0 R /Resources << {calibration}/Shading \
                 <<{listed}>> >> >>",
                number.saturating_add(1)
            )
            .into_bytes(),
        );
        bodies.push(
            format!(
                "<< /Length {} >>\nstream\n{content}\nendstream",
                content.len()
            )
            .into_bytes(),
        );
        bodies.extend(shadings);
    }
    Ok(pdf::file("2.0", "\r\n", &bodies))
}

/// The first part of `document` split into parts of a page.
///
/// # Errors
///
/// When splitting `document` fails or yields no part.
fn first_part(document: &Document) -> Made<Document> {
    let mut options = SplitOptions::default();
    options.by = SplitBy::Pages;
    options.count = 1;
    Ok(document.split(&options)?.next()?.ok_or("a part")?)
}

/// A file of one page drawing across its 72 pt an RGB image of [`FLAT`] x [`FLAT`] zeros of 8 bits, deflated:
/// 2,048 samples per inch (ISO 32000-2:2020, 8.9.5).
///
/// # Errors
///
/// Never in practice: on a number out of range.
fn flat_image_file() -> Made<Vec<u8>> {
    let content = "q 72 0 0 72 0 0 cm /Im0 Do Q";
    let data = zlib(&vec![0; FLAT.saturating_mul(FLAT).saturating_mul(3)])?;
    Ok(pdf::file("2.0", "\r\n", &[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 72 72] /Resources << /XObject << /Im0 5 0 R >> >> /Contents 4 0 R >>"
            .to_vec(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()).into_bytes(),
        [
            format!(
                "<< /Type /XObject /Subtype /Image /Width {FLAT} /Height {FLAT} /ColorSpace /DeviceRGB \
                 /BitsPerComponent 8 /Filter /FlateDecode /Length {} >>\nstream\n",
                data.len()
            )
            .as_bytes(),
            &data,
            b"\nendstream",
        ]
        .concat(),
    ]))
}

/// A file of `pages` pages, all kids of its one page tree node, whose media box and resources they inherit.
///
/// Each fills a square in RGB and shows A in an embedded TrueType font by its own content stream (ISO 32000-2:2020,
/// 7.7.3.4, 9.6.3).
///
/// # Errors
///
/// Never in practice: on a number out of range.
fn flat_tree_file(pages: usize) -> Made<Vec<u8>> {
    let font = pages.saturating_mul(2).saturating_add(3);
    let mut kids = String::new();
    let mut leaves = Vec::new();
    for (index, (page, content)) in (3_usize..)
        .step_by(2)
        .zip((4_usize..).step_by(2))
        .take(pages)
        .enumerate()
    {
        write!(kids, " {page} 0 R")?;
        leaves
            .push(format!("<< /Type /Page /Parent 2 0 R /Contents {content} 0 R >>").into_bytes());
        let text = format!("1 0 0 rg {index} 0 1 1 re f BT /F1 1 Tf (A) Tj ET");
        leaves
            .push(format!("<< /Length {} >>\nstream\n{text}\nendstream", text.len()).into_bytes());
    }
    let mut bodies = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        format!(
            "<< /Type /Pages /Kids [{kids} ] /Count {pages} /MediaBox [0 0 100 100] /Resources << /ExtGState \
             << /G0 << /LW 1 >> >> /Font << /F1 {font} 0 R >> >> >>"
        )
        .into_bytes(),
    ];
    bodies.extend(leaves);
    bodies.extend(truetype_objects(
        font.saturating_add(1),
        font.saturating_add(2),
    ));
    bodies.push(program_stream(&truetype(Vec::new())?)?);
    Ok(pdf::file("2.0", "\r\n", &bodies))
}

/// A file of one page that sets each of [`GRID_FONTS`] fonts of one CFF program in turn and draws a form drawing
/// [`GRID_FORMS`] forms, each showing glyph 2 in the font its caller set.
///
/// [`GRID_FONTS`] x [`GRID_FORMS`] ways a form is drawn (ISO 32000-2:2020, 8.10.1, 9.3.1, 9.9; TN 5176, 4, 13).
///
/// # Errors
///
/// Never in practice: on a number out of range.
fn font_grid_file() -> Made<Vec<u8>> {
    // Glyphs 0 and 1 empty, 2 a line (TN 5177, 4.1).
    let mut glyphs = vec![0, 3, 1, 1, 2, 3, 10];
    glyphs.extend([14, 14, 139, 139, 21, 239, 139, 5, 14]);
    // After the header, the name index of F, the top dict index and empty string and global subroutine indexes.
    let charstrings = 36_usize;
    let private = charstrings.saturating_add(glyphs.len());
    // CharStrings (17) and an empty Private (18) dict after them (TN 5176, 9).
    let top = [
        integer(charstrings)?,
        vec![17],
        integer(0)?,
        integer(private)?,
        vec![18],
    ]
    .concat();
    let mut program = vec![1, 0, 4, 1, 0, 1, 1, 1, 2, b'F', 0, 1, 1, 1];
    program.push(u8::try_from(top.len().saturating_add(1))?);
    program.extend(top);
    program.extend([0, 0, 0, 0]);
    program.extend(glyphs);
    let deflated = zlib(&program)?;
    let stream = |entries: &str, data: &str| {
        format!(
            "<< {entries}/Length {} >>\nstream\n{data}\nendstream",
            data.len()
        )
        .into_bytes()
    };
    let first = 8_usize;
    let forms = first.saturating_add(GRID_FONTS);
    let fonts = (0..GRID_FONTS)
        .zip(first..)
        .map(|(index, number)| format!("/F{index} {number} 0 R"))
        .collect::<Vec<_>>()
        .join(" ");
    let named = (0..GRID_FORMS)
        .zip(forms..)
        .map(|(index, number)| format!("/Y{index} {number} 0 R"))
        .collect::<Vec<_>>()
        .join(" ");
    let content = (0..GRID_FONTS)
        .map(|index| format!("/F{index} 1 Tf /X Do"))
        .collect::<Vec<_>>()
        .join("\n");
    let hub = (0..GRID_FORMS)
        .map(|index| format!("/Y{index} Do"))
        .collect::<Vec<_>>()
        .join(" ");
    let form = "/Type /XObject /Subtype /Form /BBox [0 0 100 100] /Resources";
    let mut bodies = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources << /Font << {fonts} >> /XObject << /X 5 0 R \
             >> >> /Contents 4 0 R >>"
        )
        .into_bytes(),
        stream("", &content),
        stream(&format!("{form} << /XObject << {named} >> >> "), &hub),
        b"<< /Type /FontDescriptor /FontName /Grid /Flags 32 /FontBBox [0 0 1000 1000] /ItalicAngle 0 /Ascent 800 \
          /Descent 0 /CapHeight 800 /StemV 80 /FontFile3 7 0 R >>"
            .to_vec(),
        [
            format!(
                "<< /Subtype /Type1C /Filter /FlateDecode /Length {} >>\nstream\n",
                deflated.len()
            )
            .as_bytes(),
            &deflated,
            b"\nendstream",
        ]
        .concat(),
    ];
    for width in (500_usize..).take(GRID_FONTS) {
        bodies.push(
            format!(
                "<< /Type /Font /Subtype /Type1 /BaseFont /Grid /FirstChar 33 /LastChar 33 /Widths [{width}] \
                 /FontDescriptor 6 0 R >>"
            )
            .into_bytes(),
        );
    }
    for _ in 0..GRID_FORMS {
        bodies.push(stream(&format!("{form} << >> "), "BT (!) Tj ET"));
    }
    Ok(pdf::file("2.0", "\r\n", &bodies))
}

/// Rendering every page of `file` under `limit`, as [`function_measured`] tells.
fn function_drawn(file: &[u8], limit: u64) -> (Result<(), ErrorCode>, u64, usize) {
    function_measured(file, limit, |document, progress| {
        for index in 0..document.page_count()? {
            let mut at = PageOptions::default();
            at.index = index;
            document
                .page(&at)?
                .render(&dropped()?, Some(progress), &RenderOptions::default())?;
        }
        Ok(())
    })
}

/// Opens `file` under the decoded limit `limit` and does `task` to the document, telling it a progress that counts its
/// reports: the outcome, the reports and the most bytes held allocated at once.
fn function_measured<F>(file: &[u8], limit: u64, task: F) -> (Result<(), ErrorCode>, u64, usize)
where
    F: FnOnce(&Document, &dyn Progress) -> Result<(), PdfError>,
{
    let mut source = BytesSourceOptions::default();
    source.bytes = Arc::new(file.to_vec());
    let gaps = Gaps::default();
    let (outcome, top) = peak(|| {
        let attempt = || -> Result<(), PdfError> {
            let document = Document::open(
                &Source::from_bytes(&source)?,
                Some(&policy(limit)?),
                &OpenOptions::default(),
            )?;
            task(&document, &gaps)
        };
        attempt().map_err(|error| error.code())
    });
    (outcome, gaps.reports.load(Ordering::Relaxed), top)
}

/// Saving `file` under `limit` with `options`, its output dropped, as [`function_measured`] tells.
fn function_saved(
    file: &[u8],
    limit: u64,
    options: &SaveOptions,
) -> (Result<(), ErrorCode>, u64, usize) {
    function_measured(file, limit, |document, progress| {
        drop(document.save(&dropped()?, Some(progress), options)?);
        Ok(())
    })
}

/// A file of one page showing in turn the [`TYPE3_GLYPHS`] glyphs of a Type 3 font whose [`padded_resources`] are given
/// directly.
///
/// Each glyph fills a square in its Separation space (ISO 32000-2:2020, 7.8.3, 9.6.4).
///
/// # Errors
///
/// Never: writing to a `String` does not fail.
fn glyph_resources_file() -> Made<Vec<u8>> {
    let (mut procedures, mut names, mut codes) = (String::new(), String::new(), String::new());
    let mut glyphs = Vec::new();
    for (code, glyph) in (0..TYPE3_GLYPHS).zip(6_usize..) {
        write!(procedures, " /g{code} {glyph} 0 R")?;
        write!(names, " /g{code}")?;
        write!(codes, "{code:02X}")?;
        let text = format!("100 0 d0 /CS0 cs 1 sc {code} 0 1 1 re f");
        glyphs
            .push(format!("<< /Length {} >>\nstream\n{text}\nendstream", text.len()).into_bytes());
    }
    let content = format!("BT /F1 1 Tf <{codes}> Tj ET");
    let widths = vec!["100"; usize::from(TYPE3_GLYPHS)].join(" ");
    let mut bodies = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>"
            .to_vec(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()).into_bytes(),
        format!(
            "<< /Type /Font /Subtype /Type3 /FontBBox [0 0 100 100] /FontMatrix [0.01 0 0 0.01 0 0] /CharProcs \
             <<{procedures} >> /Encoding << /Type /Encoding /Differences [0{names}] >> /FirstChar 0 /LastChar {} \
             /Widths [{widths}] /Resources {} >>",
            TYPE3_GLYPHS.saturating_sub(1),
            padded_resources()
        )
        .into_bytes(),
    ];
    bodies.extend(glyphs);
    Ok(pdf::file("2.0", "\r\n", &bodies))
}

/// Turning grey [`arrays_file`] holds no more than [`ARRAY_BOUND`] beyond what a plain save holds: objects with no
/// colour to change are not copied (ISO 32000-2:2020, 10.4.2.2).
#[test]
fn gray_arrays_are_bounded() {
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    limited_within(
        Ok(arrays_file()),
        ARRAY_LIMIT,
        &options,
        ARRAY_BOUND,
        Ok(()),
    );
}

/// Under [`CORPUS_LIMIT`], a Gray save of every PDF file of `tests/corpus/optimize/` fails with
/// [`ErrorCode::LimitExceeded`] or holds no more than [`CORPUS_SLACK`] beyond what a plain save of it holds.
///
/// This holds whatever either's outcome otherwise (ISO 32000-2:2020, 10.4.2.2).
///
/// # Panics
///
/// If the corpus cannot be read, or a Gray save not failing with [`ErrorCode::LimitExceeded`] peaks past its bound.
#[test]
fn gray_corpus_peaks_within_plain_save() {
    let options = gray_options();
    let mut past = Vec::new();
    for (name, file) in optimize_corpus(|_| true) {
        let (_, plain) = limited_peak(file.clone(), CORPUS_LIMIT, &SaveOptions::default());
        let (outcome, grey) = limited_peak(file, CORPUS_LIMIT, &options);
        let most = plain.saturating_add(CORPUS_SLACK);
        if outcome != Err(ErrorCode::LimitExceeded) && grey > most {
            past.push(format!(
                "{name}: peaks {grey} bytes, past {most}: a plain save's {plain}"
            ));
        }
    }
    assert!(
        past.is_empty(),
        "Gray saves past their bound:\n{}",
        past.join("\n")
    );
}

/// Turning grey [`direct_spaces_file`] under [`DIRECT_LIMIT`] succeeds holding no more than [`DIRECT_BOUND`] beyond
/// what a plain save holds.
///
/// What it keeps of the resources' colour space dictionary while it turns the image grey counts within the limit and
/// its caches (ISO 32000-2:2020, 7.8.3, 8.6.5.6, 8.9.5, 10.4.2.2).
#[test]
fn gray_direct_spaces_are_bounded() {
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    limited_within(
        direct_spaces_file(),
        DIRECT_LIMIT,
        &options,
        DIRECT_BOUND,
        Ok(()),
    );
}

/// Turning grey [`contents_file`] of one page drawing [`DISTINCT_STREAMS`] streams under a decoded limit of
/// [`DISTINCT_LIMIT`] works.
///
/// It holds no more than [`DISTINCT_BOUND`] beyond what a plain save holds (ISO 32000-2:2020, 7.8.2, 10.4.2.2).
#[test]
fn gray_distinct_streams_are_bounded() {
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    limited_within(
        contents_file(1, DISTINCT_STREAMS),
        DISTINCT_LIMIT,
        &options,
        DISTINCT_BOUND,
        Ok(()),
    );
}

/// Turning grey [`contents_file`] of one page drawing [`SCALED_STREAMS`] streams reads at most four times the bytes a
/// plain save reads and reports progress between each two.
///
/// Beyond those, each use reads its stream and the reader's window once to measure and once to write, not the page's
/// other streams (ISO 32000-2:2020, 7.8.2, 10.4.2.2).
///
/// # Panics
///
/// If the file cannot be made or saved, the grey save reads more than four times the plain one, or it reports progress
/// fewer than [`SCALED_STREAMS`] - 1 times.
#[test]
fn gray_distinct_streams_reads_are_near_plain() {
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    let between = u64::try_from(SCALED_STREAMS.saturating_sub(1)).unwrap_or(u64::MAX);
    let found = contents_file(1, SCALED_STREAMS)
        .and_then(|file| {
            Ok((
                save_reads(&file, None, &SaveOptions::default())?,
                save_progress(&file, None, &options)?,
            ))
        })
        .map_err(|error| error.to_string());
    assert!(
        matches!(
            found,
            Ok((plain, (grey, _, reports)))
                if (1..=plain.saturating_mul(4)).contains(&grey) && reports >= between
        ),
        "bytes read plain, then grey, the most between reports and the reports {found:?}"
    );
}

/// Turning grey [`drawn_shadings_file`] of [`DRAWN_OWN_PAGES`] pages under its `DefaultRGB` under [`DRAWN_OWN_LIMIT`]
/// succeeds, holding no more than [`DRAWN_OWN_BOUND`] beyond what a plain save holds.
///
/// The grey functions it holds to write count at the size they take beside what it notes of each shading drawn
/// (ISO 32000-2:2020, 7.3.10, 7.10.3, 8.6.5.6, 8.7.4.5.3, 10.4.2.2).
#[test]
fn gray_drawn_own_functions_are_bounded() {
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    limited_within(
        drawn_shadings_file(DRAWN_OWN_PAGES, true),
        DRAWN_OWN_LIMIT,
        &options,
        DRAWN_OWN_BOUND,
        Ok(()),
    );
}

/// Turning grey [`drawn_shadings_file`] of [`DRAWN_PAGES`] pages in `DeviceGray` under [`DRAWN_LIMIT`] fails
/// `LimitExceeded`, holding no more than [`DRAWN_BOUND`] beyond what a plain save holds.
///
/// What it notes of each shading drawn counts (ISO 32000-2:2020, 7.3.10, 8.7.4.5.3).
#[test]
fn gray_drawn_shadings_are_bounded() {
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    limited_within(
        drawn_shadings_file(DRAWN_PAGES, false),
        DRAWN_LIMIT,
        &options,
        DRAWN_BOUND,
        Err(ErrorCode::LimitExceeded),
    );
}

/// Turning grey [`flat_tree_file`] reads in proportion to its pages and reports progress between them
/// (ISO 32000-2:2020, 7.7.3.4, 10.4.2.2).
#[test]
fn gray_flat_tree_is_bounded() {
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    scaled_within(flat_tree_file, FLAT_PAGES, &options);
}

/// Turning grey [`scopes_file`] under [`SCOPES_LIMIT`] succeeds holding no more than [`SCOPES_BOUND`] beyond what a
/// plain save holds.
///
/// What it keeps of the forms' resources while it turns their images grey counts within the limit and its caches
/// (ISO 32000-2:2020, 7.8.3, 8.6.5.6, 8.9.5, 8.10.1, 10.4.2.2).
#[test]
fn gray_form_scopes_are_bounded() {
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    limited_within(scopes_file(), SCOPES_LIMIT, &options, SCOPES_BOUND, Ok(()));
}

/// Under [`FUNCTION_LIMIT`], where a render of every page of each of [`FUNCTION_FILES`] and a plain save work, a Gray
/// save works too.
///
/// It makes no more progress reports than [`FUNCTION_WORK`] for each the render makes and one for each shading, and
/// holds no more than [`FUNCTION_BOUND`] beyond what the render and the plain save hold (ISO 32000-2:2020, 7.10.5,
/// 8.7.4.5.3, 10.4.2.2).
///
/// # Panics
///
/// If a file cannot be read, a render or save fails, or the Gray save passes its bound of reports or bytes.
#[test]
fn gray_function_limits_within_render() {
    for name in FUNCTION_FILES {
        let read = fs::read(format!(
            "{}/../corpus/optimize/{name}",
            env!("CARGO_MANIFEST_DIR")
        ));
        assert!(read.is_ok(), "{name}: read {read:?}");
        let file = read.unwrap_or_default();
        let drawn = function_drawn(&file, FUNCTION_LIMIT);
        let plain = function_saved(&file, FUNCTION_LIMIT, &SaveOptions::default());
        let mut options = SaveOptions::default();
        options.color_space = Some(ColorSpace::Gray);
        let grey = function_saved(&file, FUNCTION_LIMIT, &options);
        let outcomes = (drawn.0, plain.0, grey.0);
        assert_eq!(
            outcomes,
            (Ok(()), Ok(()), Ok(())),
            "{name}: render, plain and Gray save"
        );
        let most = drawn
            .1
            .saturating_mul(FUNCTION_WORK)
            .saturating_add(FUNCTION_SHADINGS);
        assert!(
            grey.1 <= most,
            "{name}: {} progress reports, past {most}: a render's {}",
            grey.1,
            drawn.1
        );
        let held = drawn
            .2
            .saturating_add(plain.2)
            .saturating_add(FUNCTION_BOUND);
        assert!(
            (1..=held).contains(&grey.2),
            "{name}: peaks {} bytes, past {held}: a render's {}, a plain save's {}",
            grey.2,
            drawn.2,
            plain.2
        );
    }
}

/// Turning grey [`glyph_resources_file`] under a decoded limit of [`TYPE3_LIMIT`] succeeds holding no more than
/// [`TYPE3_BOUND`] beyond what a plain save holds.
///
/// Its glyphs share the resources of their font (ISO 32000-2:2020, 7.8.3, 9.6.4, 10.4.2.2).
#[test]
fn gray_glyph_resources_are_bounded() {
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    limited_within(
        glyph_resources_file(),
        TYPE3_LIMIT,
        &options,
        TYPE3_BOUND,
        Ok(()),
    );
}

/// Turning grey [`held_spaces_file`] under a decoded limit of [`SPACE_LIMIT`] succeeds holding no more than
/// [`SPACE_BOUND`] beyond what a plain save holds.
///
/// What a page's colour spaces hold is held for its work alone (ISO 32000-2:2020, 7.8.3, 8.6.8, 8.10.1).
#[test]
fn gray_held_spaces_are_bounded() {
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    limited_within(
        held_spaces_file(),
        SPACE_LIMIT,
        &options,
        SPACE_BOUND,
        Ok(()),
    );
}

/// Turning grey [`held_tints_file`] whose pages draw by a form they share is bounded (ISO 32000-2:2020, 7.10.2, 8.6.6.4,
/// 8.10.1, 10.4.2.2).
#[test]
fn gray_held_tints_are_bounded() {
    gray_held_tints_within(true);
}

/// Turning grey [`held_tints_file`] whose pages draw by a content stream they share after their own is bounded
/// (ISO 32000-2:2020, 7.8.2, 7.10.2, 8.6.6.4, 10.4.2.2).
#[test]
fn gray_held_tints_shared_stream_is_bounded() {
    gray_held_tints_within(false);
}

/// Asserts that turning grey [`held_tints_file`] of `form` under a decoded limit of [`HELD_LIMIT`] succeeds holding no
/// more than [`HELD_BOUND`] beyond what a plain save holds.
///
/// What a page's colours need is held for its work alone.
fn gray_held_tints_within(form: bool) {
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    limited_within(
        held_tints_file(form),
        HELD_LIMIT,
        &options,
        HELD_BOUND,
        Ok(()),
    );
}

/// Turning grey `gray-huge-category.pdf` under [`HUGE_CATEGORY_LIMIT`] costs at most [`RENDER_TIMES`] a render beyond a
/// plain save.
///
/// Its 11 pages share an `XObject` dictionary of 16,000 entries that no content names, beside a `DefaultRGB`: like the
/// render it reads the dictionary by key, not whole (ISO 32000-2:2020, 7.8.3, 10.4.2.2).
#[test]
fn gray_huge_category_is_bounded_by_render() {
    gray_within_render("gray-huge-category.pdf", HUGE_CATEGORY_LIMIT);
}

/// Turning grey [`flat_image_file`] reads at most twice the bytes a plain save reads (ISO 32000-2:2020, 8.9.5,
/// 10.4.2.2).
#[test]
fn gray_image_reads_are_bounded() {
    gray_image_reads_within(None);
}

/// Asserts that turning grey [`flat_image_file`], downsampled to `resolution` where given, reads at most twice the
/// bytes a plain save reads: its image is decoded once, not again for each coding tried.
///
/// # Panics
///
/// If the file cannot be made or saved, or the grey save reads more than twice the bytes of the plain one.
fn gray_image_reads_within(resolution: Option<u32>) {
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    options.image_resolution = resolution;
    let found = flat_image_file()
        .and_then(|file| {
            Ok((
                save_reads(&file, None, &SaveOptions::default())?,
                save_reads(&file, None, &options)?,
            ))
        })
        .map_err(|error| error.to_string());
    assert!(
        matches!(found, Ok((plain, grey)) if (1..=plain.saturating_mul(2)).contains(&grey)),
        "bytes read plain and grey {found:?}"
    );
}

/// Turning grey [`inline_functions_file`] of [`INLINE_HOLDERS`] shadings under [`INLINE_LIMIT`] allocates beyond the
/// file of none at most four times what one of a quarter as many does.
///
/// It allocates at most [`INLINE_SLACK`] more: once the first page's grey functions fill what the limit lets turning
/// grey hold to write once, the second page's, each then written as a stream where the dictionary listing it holds it,
/// are compared with those before without writing them out (ISO 32000-2:2020, 7.3.8, 7.10.5, 8.7.4.5.3, 10.4.2.2).
///
/// # Panics
///
/// If a file cannot be made or saved, or the larger allocates past the bound.
#[test]
fn gray_inline_functions_allocations_are_bounded() {
    let found = inline_functions_file(0, false)
        .and_then(|file| grey_allocations(file, Some(INLINE_LIMIT)))
        .and_then(|none| {
            grey_scaled(
                |count| inline_functions_file(count, false),
                INLINE_HOLDERS,
                Some(INLINE_LIMIT),
            )
            .map(|(few, many)| (none, few, many))
        })
        .map_err(|error| error.to_string());
    assert!(
        matches!(found, Ok((none, few, many)) if many.saturating_sub(none)
            <= few.saturating_sub(none).saturating_mul(4).saturating_add(INLINE_SLACK)),
        "bytes allocated with none of the shadings, a quarter, then all {found:?}"
    );
}

/// Turning grey [`held_inline_file`] under [`HELD_INLINE_LIMIT`], 4/3 of its image, fails, as the rewrite and the
/// image's reader each hold the image.
///
/// It holds no more than [`HELD_INLINE_BOUND`] beyond what a plain save holds (ISO 32000-2:2020, 8.9.7, 10.4.2.2).
#[test]
fn gray_inline_held_twice_is_counted() {
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    limited_within(
        held_inline_file(),
        HELD_INLINE_LIMIT,
        &options,
        HELD_INLINE_BOUND,
        Err(ErrorCode::LimitExceeded),
    );
}

/// Turning grey a page whose inline 1-bit image of [`SIDE`] x [`SIDE`] samples, 2 MiB decoded, takes 16 MiB at 8 bits
/// holds no more than [`GRAY_INLINE_BOUND`] (ISO 32000-2:2020, 8.9.7, 10.4.2.2).
#[test]
fn gray_inline_is_bounded() {
    grey_within(inline_image_file(), GRAY_INLINE_BOUND);
}

/// Turning grey [`intent_shadings_file`], of a form, then of a glyph, under [`INTENT_LIMIT`], at which its page
/// renders, succeeds holding no more than [`INTENT_BOUND`] beyond what a plain save holds.
///
/// The shadings painted under the intent turn grey with the form's or font's resources at hand, not read again
/// (ISO 32000-2:2020, 7.8.3, 8.6.5.8, 8.7.4.5.3, 8.10.1, 9.6.4, 10.4.2.2).
///
/// # Panics
///
/// If a file cannot be made, its page does not render under [`INTENT_LIMIT`], or as [`limited_within`].
#[test]
fn gray_intent_shadings_are_bounded() {
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    for glyph in [false, true] {
        let file = intent_shadings_file(glyph).map_err(|error| error.to_string());
        let drawn = file.clone().map(|bytes| rendered(bytes, INTENT_LIMIT));
        assert_eq!(drawn, Ok(Ok(())), "render, of a glyph: {glyph}");
        limited_within(
            file.map_err(Into::into),
            INTENT_LIMIT,
            &options,
            INTENT_BOUND,
            Ok(()),
        );
    }
}

/// Turning grey [`kept_contents_file`] under [`KEPT_LIMIT`], whose page's Contents array is read while its object
/// stream is kept decoded, holds no more than [`KEPT_BOUND`] (ISO 32000-2:2020, 7.5.7, 7.8.2, 10.4.2.2).
///
/// # Panics
///
/// If the file cannot be made or saved, or the peak is 0 or past [`KEPT_BOUND`].
#[test]
fn gray_kept_contents_is_bounded() {
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    let found = kept_contents_file()
        .map_err(|error| error.to_string())
        .map(|file| limited_peak(file, KEPT_LIMIT, &options));
    assert!(matches!(&found, Ok((Ok(()), _))), "outcome {found:?}");
    let top = found.map_or(0, |(_, bytes)| bytes);
    assert!((1..=KEPT_BOUND).contains(&top), "peak {top} bytes");
}

/// Turning grey [`leading_file`], and [`spaced_font_file`] with its font given directly and by reference, under
/// [`LEADING_LIMIT`] fails [`ErrorCode::LimitExceeded`].
///
/// It holds no more than [`LEADING_BOUND`], or [`SPACED_BOUND`], beyond what a plain save holds: each use copies the
/// objects leading to its glyph, or the font given directly, at their size (ISO 32000-2:2020, 7.3.10, 9.6.4).
#[test]
fn gray_leading_copies_are_bounded() {
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    for (file, bound) in [
        (leading_file(), LEADING_BOUND),
        (spaced_font_file(true), SPACED_BOUND),
        (spaced_font_file(false), SPACED_BOUND),
    ] {
        limited_within(
            file,
            LEADING_LIMIT,
            &options,
            bound,
            Err(ErrorCode::LimitExceeded),
        );
    }
}

/// Under [`CORPUS_LIMIT`], a Gray save of each `tests/corpus/optimize/gray-*limit*.pdf` takes no more than
/// [`WORK_TIMES`] the work a render of every page of it takes and [`PAGE_WORK`] for each page.
///
/// This holds whatever either's outcome (ISO 32000-2:2020, 10.4.2.2).
///
/// # Panics
///
/// If the corpus cannot be read, or a Gray save takes more work than its bound.
#[test]
fn gray_limits_work_within_render() {
    let options = gray_options();
    let mut past = Vec::new();
    let limits = |stem: &str| {
        stem.strip_prefix("gray-")
            .is_some_and(|rest| rest.contains("limit"))
    };
    for (name, file) in optimize_corpus(limits) {
        let start = starlightpdf::work_spent();
        let (rendered, _, _) = function_drawn(&file, CORPUS_LIMIT);
        let drawn = starlightpdf::work_spent().saturating_sub(start);
        let begun = starlightpdf::work_spent();
        let (saved, _, _) = function_saved(&file, CORPUS_LIMIT, &options);
        let grey = starlightpdf::work_spent().saturating_sub(begun);
        let most = drawn
            .saturating_mul(WORK_TIMES)
            .saturating_add(pages(&file).saturating_mul(PAGE_WORK));
        if grey > most {
            past.push(format!(
                "{name}: Gray save ({saved:?}) takes {grey} work, past {most}: a render's ({rendered:?}) {drawn}"
            ));
        }
    }
    assert!(
        past.is_empty(),
        "Gray saves past their work:\n{}",
        past.join("\n")
    );
}

/// Turning grey [`own_functions_file`] of [`LISTED_OWN_SHADINGS`] given directly under [`LISTED_OWN_LIMIT`] succeeds
/// holding no more than [`LISTED_OWN_BOUND`] beyond what a plain save holds.
///
/// The grey functions it makes for the dictionary that lists them count while it makes the next (ISO 32000-2:2020,
/// 7.10.3, 7.10.4, 8.6.5.6, 8.7.4.5.3, 10.4.2.2).
#[test]
fn gray_listed_own_functions_are_bounded() {
    own_functions_within(
        LISTED_OWN_SHADINGS,
        true,
        LISTED_OWN_LIMIT,
        LISTED_OWN_BOUND,
    );
}

/// Turning grey [`listed_file`] under [`LISTED_LIMIT`] succeeds holding no more than [`LISTED_BOUND`] beyond what a
/// plain save holds.
///
/// What it keeps of the pages' resources between jobs counts while jobs that do not use it run (ISO 32000-2:2020,
/// 7.8.3, 8.4.5, 8.7.4.2, 8.10.1, 10.4.2.2).
#[test]
fn gray_listed_resources_are_bounded() {
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    limited_within(listed_file(), LISTED_LIMIT, &options, LISTED_BOUND, Ok(()));
}

/// Turning grey [`listed_shadings_file`] of four times [`LISTED_SHADINGS`] shadings reads at most [`SHADINGS_SLACK`]
/// more than one of [`LISTED_SHADINGS`].
///
/// The tint function of the space they share is not read again for each, nor dropped for the `DefaultRGB` read beside
/// it (ISO 32000-2:2020, 8.6.5.6, 8.6.6.4, 8.7.4.5.3, 10.4.2.2).
///
/// # Panics
///
/// If a file cannot be made or saved, or the larger reads more than [`SHADINGS_SLACK`] past the smaller.
#[test]
fn gray_listed_shadings_reads_are_bounded() {
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    let found = listed_shadings_file(LISTED_SHADINGS)
        .and_then(|few| save_reads(&few, None, &options))
        .and_then(|few| {
            let many = listed_shadings_file(LISTED_SHADINGS.saturating_mul(4))?;
            Ok((few, save_reads(&many, None, &options)?))
        })
        .map_err(|error| error.to_string());
    assert!(
        matches!(found, Ok((few, many)) if (1..=few.saturating_add(SHADINGS_SLACK)).contains(&many)),
        "bytes read with a quarter of the shadings, then with all {found:?}"
    );
}

/// Turning grey [`long_font_name_file`] under a decoded limit of [`TYPE3_LIMIT`] succeeds holding no more than
/// [`TYPE3_BOUND`] beyond what a plain save holds.
///
/// Each form shows the glyph of the font its caller set, known by its name (ISO 32000-2:2020, 7.8.3, 9.3.1, 9.6.4,
/// 10.4.2.2).
#[test]
fn gray_long_font_name_is_bounded() {
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    limited_within(
        long_font_name_file(),
        TYPE3_LIMIT,
        &options,
        TYPE3_BOUND,
        Ok(()),
    );
}

/// Under [`MESH_LIMIT`], where a render of each of [`MESH_FILES`] and a plain save work, a Gray save works too.
///
/// It makes no more progress reports than [`MESH_WORK`] for each the render makes and one for each mesh, and holds no
/// more than [`MESH_BOUND`] beyond what the render and the plain save hold (ISO 32000-2:2020, 7.10.5, 8.6.6.5,
/// 8.7.4.5.6, 10.4.2.2).
///
/// # Panics
///
/// If a file cannot be read, a render or save fails, or the Gray save passes its bound of reports or bytes.
#[test]
fn gray_mesh_limits_within_render() {
    for (name, meshes) in MESH_FILES {
        let read = fs::read(format!(
            "{}/../corpus/optimize/{name}",
            env!("CARGO_MANIFEST_DIR")
        ));
        assert!(read.is_ok(), "{name}: read {read:?}");
        let file = read.unwrap_or_default();
        let drawn = function_drawn(&file, MESH_LIMIT);
        let plain = function_saved(&file, MESH_LIMIT, &SaveOptions::default());
        let mut options = SaveOptions::default();
        options.color_space = Some(ColorSpace::Gray);
        let grey = function_saved(&file, MESH_LIMIT, &options);
        assert_eq!(
            (drawn.0, plain.0, grey.0),
            (Ok(()), Ok(()), Ok(())),
            "{name}: render, plain and Gray save"
        );
        let most = drawn.1.saturating_mul(MESH_WORK).saturating_add(meshes);
        assert!(
            grey.1 <= most,
            "{name}: {} progress reports, past {most}: a render's {}",
            grey.1,
            drawn.1
        );
        let held = drawn.2.saturating_add(plain.2).saturating_add(MESH_BOUND);
        assert!(
            (1..=held).contains(&grey.2),
            "{name}: peaks {} bytes, past {held}: a render's {}, a plain save's {}",
            grey.2,
            drawn.2,
            plain.2
        );
    }
}

/// Turning grey [`nested_operands_file`] under [`NESTED_LIMIT`], less than the strings its forms hold while those after
/// them run, fails as a render does.
///
/// It holds no more than [`NESTED_BOUND`] beyond what a plain save holds (ISO 32000-2:2020, 7.8.2, 8.10.1).
#[test]
fn gray_nested_operands_are_counted() {
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    limited_within(
        nested_operands_file(),
        NESTED_LIMIT,
        &options,
        NESTED_BOUND,
        Err(ErrorCode::LimitExceeded),
    );
}

/// Turning grey [`nested_tints_file`] under [`SHADED_LIMIT`] succeeds holding no more than [`SHADED_BOUND`] beyond what
/// a plain save holds.
///
/// Turning the image grey within turning the resources grey leaves room for the shading's tint they keep
/// (ISO 32000-2:2020, 7.8.3, 7.10.2, 8.6.5.6, 8.6.6.4, 8.9.5, 10.4.2.2).
#[test]
fn gray_nested_tints_are_bounded() {
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    limited_within(
        nested_tints_file(),
        SHADED_LIMIT,
        &options,
        SHADED_BOUND,
        Ok(()),
    );
}

/// Turning grey a page whose comment and whose one operation each take [`OPERANDS`] bytes holds no more than
/// [`GRAY_OPERANDS_BOUND`].
///
/// Of those, the renderer keeps no comment and 64 operands (ISO 32000-2:2020, 7.2.4, 7.8.2, 10.4.2.2).
#[test]
fn gray_operands_are_bounded() {
    grey_within(operands_file(), GRAY_OPERANDS_BOUND);
}

/// Options of a save turning every colour grey.
fn gray_options() -> SaveOptions {
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    options
}

/// Turning grey [`ordered_pages_file`] under a decoded limit of [`ORDERED_LIMIT`] reads at most twice the bytes it
/// reads under the default limit.
///
/// Either way its object stream, read in order, is decoded at most twice (ISO 32000-2:2020, 7.5.7, 10.4.2.2).
///
/// # Panics
///
/// If the file cannot be made or saved, or the limited save reads more than twice the bytes of the other.
#[test]
fn gray_ordered_pages_reads_are_bounded() {
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    let found = ordered_pages_file()
        .and_then(|file| {
            Ok((
                save_reads(&file, None, &options)?,
                save_reads(&file, Some(ORDERED_LIMIT), &options)?,
            ))
        })
        .map_err(|error| error.to_string());
    assert!(
        matches!(found, Ok((free, limited)) if (1..=free.saturating_mul(2)).contains(&limited)),
        "bytes read under the default limit, then under the limit {found:?}"
    );
}

/// Turning grey [`own_functions_file`] of [`OWN_SHADINGS`] by reference under [`OWN_LIMIT`] succeeds holding no more
/// than [`OWN_BOUND`] beyond what a plain save holds.
///
/// The grey functions it makes count at the size they take (ISO 32000-2:2020, 7.10.3, 7.10.4, 8.6.5.6, 8.7.4.5.3,
/// 10.4.2.2).
#[test]
fn gray_own_functions_are_bounded() {
    own_functions_within(OWN_SHADINGS, false, OWN_LIMIT, OWN_BOUND);
}

/// Turning grey [`own_images_file`] of images, then of shadings, reads in proportion to them and reports progress
/// between each two (ISO 32000-2:2020, 8.6.5.6, 8.7.4.5.3, 8.9.5).
#[test]
fn gray_own_images_report_progress() {
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    for shaded in [false, true] {
        scaled_within(|count| own_images_file(count, shaded), OWN_PARTS, &options);
    }
}

/// Turning grey [`resources_file`] under its page's own resources reads in proportion to its streams and reports
/// progress between them.
///
/// Those resources, which grow with them, are not read again for each (ISO 32000-2:2020, 7.8.2, 7.8.3, 10.4.2.2).
#[test]
fn gray_own_resources_reads_are_bounded() {
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    scaled_within(
        |streams| resources_file(streams, false),
        OWN_STREAMS,
        &options,
    );
}

/// Turning grey [`padded_members_file`] holds no more than [`PADDED_BOUND`] beyond what a plain save holds.
///
/// Its object stream decodes past its members to near its decoded limit (ISO 32000-2:2020, 7.5.7, 10.4.2.2).
#[test]
fn gray_padded_members_are_bounded() {
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    limited_within(
        padded_members_file(),
        PADDED_LIMIT,
        &options,
        PADDED_BOUND,
        Ok(()),
    );
}

/// Turning grey [`page_members_file`], whose pages and their resources are members of one object stream, reads no more
/// than a plain save does and twice the file (ISO 32000-2:2020, 7.5.7, 10.4.2.2).
#[test]
fn gray_page_members_reads_are_bounded() {
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    page_members_reads_within(&options);
}

/// Turning grey [`renamed_file`] of [`RENAMED_STREAMS`] streams allocates at most four times what turning grey one of a
/// quarter as many does, and [`RENAMED_SLACK`] more.
///
/// Each stream draws the form under its own colour, and its copy names its form copy without going through the names of
/// every other stream's (ISO 32000-2:2020, 7.8.2, 7.8.3).
///
/// # Panics
///
/// If a file cannot be made or saved, or the larger allocates past the bound.
#[test]
fn gray_page_renames_are_linear() {
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    let found = [
        RENAMED_STREAMS.checked_div(4).unwrap_or_default(),
        RENAMED_STREAMS,
    ]
    .map(|streams| {
        renamed_file(streams)
            .map_err(|error| error.to_string())
            .map(|file| {
                let mut source = BytesSourceOptions::default();
                source.bytes = Arc::new(file);
                allocated(|| -> Result<(), PdfError> {
                    let document = Document::open(
                        &Source::from_bytes(&source)?,
                        None,
                        &OpenOptions::default(),
                    )?;
                    drop(document.save(&dropped()?, None, &options)?);
                    Ok(())
                })
            })
    });
    assert!(
        matches!(
            &found,
            [Ok((Ok(()), few)), Ok((Ok(()), many))] if *many <= few.saturating_mul(4).saturating_add(RENAMED_SLACK)
        ),
        "outcomes and bytes allocated turning grey a quarter as many streams, then all {found:?}"
    );
}

/// Turning grey the part of a page split from [`annotated_file`] reads at most twice the bytes a plain save of it reads
/// (ISO 32000-2:2020, 7.5.7, 10.4.2.2).
#[test]
fn gray_part_reads_are_bounded() {
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    part_reads_within(&options);
}

/// Turning grey [`own_images_file`] of [`OWN_PARTS`] images, then of as many shadings, and [`named_forms_file`] of as
/// many forms allocates at most four times what one of a quarter as many does.
///
/// It allocates at most [`PARTS_SLACK`] more: the page's resources, which grow with them, are not read again for each
/// (ISO 32000-2:2020, 7.8.3, 8.6.5.6, 8.6.8, 8.7.4.5.3, 8.9.5, 8.10.1).
///
/// # Panics
///
/// If a file cannot be made or saved, or a larger one allocates past the bound.
#[test]
fn gray_parts_allocations_are_bounded() {
    let found = [
        grey_scaled(|count| own_images_file(count, false), OWN_PARTS, None),
        grey_scaled(|count| own_images_file(count, true), OWN_PARTS, None),
        grey_scaled(named_forms_file, OWN_PARTS, None),
    ]
    .map(|scaled| scaled.map_err(|error| error.to_string()));
    assert!(
        found.iter().all(|scaled| matches!(
            *scaled,
            Ok((few, many)) if many <= few.saturating_mul(4).saturating_add(PARTS_SLACK)
        )),
        "bytes allocated with a quarter of the parts, then with all, for images, shadings and forms {found:?}"
    );
}

/// Under [`PER_USE_LIMIT`], where a render of [`contents_file`] of one page drawing [`PER_USE_STREAMS`] distinct
/// streams and a plain save work, a Gray save works too.
///
/// It holds no more than [`PER_USE_BOUND`] beyond what the render and the plain save hold (ISO 32000-2:2020, 7.8.2,
/// 10.4.2.2).
///
/// # Panics
///
/// If the file cannot be made, a render or save fails, or the Gray save's peak passes its bound.
#[test]
fn gray_per_use_limits_within_render() {
    let made = contents_file(1, PER_USE_STREAMS);
    assert!(made.is_ok(), "made {made:?}");
    let file = made.unwrap_or_default();
    let drawn = function_drawn(&file, PER_USE_LIMIT);
    let plain = function_saved(&file, PER_USE_LIMIT, &SaveOptions::default());
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    let grey = function_saved(&file, PER_USE_LIMIT, &options);
    assert_eq!(
        (drawn.0, plain.0, grey.0),
        (Ok(()), Ok(()), Ok(())),
        "render, plain and Gray save"
    );
    let held = drawn
        .2
        .saturating_add(plain.2)
        .saturating_add(PER_USE_BOUND);
    assert!(
        (1..=held).contains(&grey.2),
        "peaks {} bytes, past {held}: a render's {}, a plain save's {}",
        grey.2,
        drawn.2,
        plain.2
    );
}

/// Turning grey `gray-reference-chains.pdf` under [`CHAINS_LIMIT`] costs at most [`RENDER_TIMES`] a render beyond a
/// plain save.
///
/// Its 5 pages share a `Pattern` dictionary of 2,004 entries reaching their patterns through chains of up to 254
/// references, or loops of them, of which content draws four (ISO 32000-2:2020, 7.3.10, 7.8.3, 10.4.2.2).
#[test]
fn gray_reference_chains_are_bounded_by_render() {
    gray_within_render("gray-reference-chains.pdf", CHAINS_LIMIT);
}

/// Turning grey [`many_names_file`] of [`NAMED_FORMS`] forms, [`clashing_names_file`] of [`CLASHING`] keys and twice as
/// many draws, and [`chained_names_file`] of [`CHAINED`] names is linear.
///
/// The last two grow as the square of their keys. Each allocates at most four times what turning grey one of a quarter
/// as many forms, or half as many keys, draws or names, does, and [`NAMED_SLACK`] more: the names given forms drawn
/// otherwise read their dictionary once, and its keys once, not for each (ISO 32000-2:2020, 7.8.3).
///
/// # Panics
///
/// If a file cannot be made or saved, a larger one allocates past the bound, or its output holds its name no more times
/// than it has keys.
#[test]
fn gray_renamed_names_are_linear() {
    let quarter = NAMED_FORMS.checked_div(4).unwrap_or_default();
    let half = CLASHING.checked_div(2).unwrap_or_default();
    // Each larger file names a form again: `F0` by a dotted name, `Fm` past its keys, each of `A`'s names by `.0`.
    let found = [
        (
            many_names_file(quarter),
            many_names_file(NAMED_FORMS),
            b"/F0.".as_slice(),
            0,
        ),
        (
            clashing_names_file(half, CLASHING),
            clashing_names_file(CLASHING, CLASHING.saturating_mul(2)),
            b"/Fm.0".as_slice(),
            CLASHING,
        ),
        (
            chained_names_file(CHAINED.checked_div(2).unwrap_or_default()),
            chained_names_file(CHAINED),
            b".0 ".as_slice(),
            CHAINED.saturating_sub(1),
        ),
    ]
    .map(|(few, many, name, keys)| {
        let measured = (grey_allocated(few, name), grey_allocated(many, name));
        measured
            .0
            .and_then(|one| Ok((one.0, measured.1?, keys)))
            .map_err(|error| error.to_string())
    });
    assert!(
        found.iter().all(|each| matches!(
            *each,
            Ok((few, (many, named), keys))
                if many <= few.saturating_mul(4).saturating_add(NAMED_SLACK) && named > keys
        )),
        "bytes allocated turning grey the smaller files, then the larger, the names it writes and the keys \
         {found:?}"
    );
}

/// Turning grey [`flat_image_file`] and downsampling it to 72 samples per inch reads at most twice the bytes a plain
/// save reads (ISO 32000-2:2020, 8.9.5, 10.4.2.2).
#[test]
fn gray_resized_image_reads_are_bounded() {
    gray_image_reads_within(Some(72));
}

/// Turning grey [`resources_file`] of [`OWN_STREAMS`] streams, under its page's own resources and under inherited ones,
/// allocates at most four times what one of a quarter as many does.
///
/// It allocates at most [`RESOURCES_SLACK`] more: the resources are not copied for each stream drawn with them
/// (ISO 32000-2:2020, 7.7.3.4, 7.8.3, 10.4.2.2).
///
/// # Panics
///
/// If a file cannot be made or saved, or a larger one allocates past the bound.
#[test]
fn gray_resources_allocations_are_bounded() {
    let found = [false, true].map(|inherited| {
        grey_scaled(
            |streams| resources_file(streams, inherited),
            OWN_STREAMS,
            None,
        )
        .map_err(|error| error.to_string())
    });
    assert!(
        found.iter().all(|scaled| matches!(
            *scaled,
            Ok((few, many)) if many <= few.saturating_mul(4).saturating_add(RESOURCES_SLACK)
        )),
        "bytes allocated with a quarter of the streams, then with all, under own resources, then inherited {found:?}"
    );
}

/// Turning grey [`inline_functions_file`] of [`SAMPLED_SHADINGS`] shadings in a `CalRGB` space under [`INLINE_LIMIT`]
/// fails `LimitExceeded`.
///
/// It holds no more than [`SAMPLED_BOUND`] beyond what a plain save holds: once the first page's grey functions fill
/// what the limit lets turning grey hold to write once, the second page's grey samples, each held in the dictionary
/// listing it, count (ISO 32000-2:2020, 7.10.5, 8.6.5.3, 8.7.4.5.3).
#[test]
fn gray_sampled_functions_are_bounded() {
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    limited_within(
        inline_functions_file(SAMPLED_SHADINGS, true),
        INLINE_LIMIT,
        &options,
        SAMPLED_BOUND,
        Err(ErrorCode::LimitExceeded),
    );
}

/// Turning grey [`saved_choices_file`] under a decoded limit of [`CHOSEN_LIMIT`] works, holding no more than
/// [`CHOSEN_BOUND`] beyond what a plain save holds.
///
/// Each state saved shares the names chosen (ISO 32000-2:2020, 8.4.2).
#[test]
fn gray_saved_choices_are_bounded() {
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    limited_within(
        Ok(saved_choices_file()),
        CHOSEN_LIMIT,
        &options,
        CHOSEN_BOUND,
        Ok(()),
    );
}

/// Turning grey [`shaded_tints_file`] under [`SHADED_LIMIT`] succeeds holding no more than [`SHADED_BOUND`] beyond what
/// a plain save holds.
///
/// What it keeps of one shading's space while it turns the other grey counts within the limit and its caches
/// (ISO 32000-2:2020, 7.10.2, 8.6.5.6, 8.6.6.4, 8.7.4.5.3, 10.4.2.2).
#[test]
fn gray_shaded_tints_are_bounded() {
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    limited_within(
        shaded_tints_file(),
        SHADED_LIMIT,
        &options,
        SHADED_BOUND,
        Ok(()),
    );
}

/// Turning grey [`shared_category_file`] under [`CATEGORY_LIMIT`] succeeds holding no more than [`CATEGORY_BOUND`]
/// beyond what a plain save holds.
///
/// What it keeps of the colour space dictionary each form's resources share counts within the limit and its caches
/// (ISO 32000-2:2020, 7.8.3, 8.6.6.4, 8.6.8, 8.10.1, 10.4.2.2).
#[test]
fn gray_shared_category_is_bounded() {
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    limited_within(
        shared_category_file(),
        CATEGORY_LIMIT,
        &options,
        CATEGORY_BOUND,
        Ok(()),
    );
}

/// Turning grey [`category_holders_file`] reads at most four times what one of a quarter as many forms reads, and the
/// larger file once more.
///
/// The larger file holds [`HOLDERS`] forms sharing references, beside a null `DefaultRGB` or behind a dictionary that
/// stays in colour, shared or each form's own, or [`DIRECT_HOLDERS`] sharing shadings given directly: the dictionary
/// they share is not read again for each (ISO 32000-2:2020, 7.3.9, 7.3.10, 7.8.3, 8.6.5.6, 8.7.4.3, 8.10.1, 10.4.2.2).
///
/// # Panics
///
/// If a file cannot be made or saved, or a larger one reads past the bound.
#[test]
fn gray_shared_category_reads_are_bounded() {
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    let found = [
        (Shared::Unset, HOLDERS),
        (Shared::Behind, HOLDERS),
        (Shared::BehindOwn, HOLDERS),
        (Shared::Direct, DIRECT_HOLDERS),
    ]
    .map(|(shared, holders)| {
        scaled_reads(
            |count| category_holders_file(count, shared),
            holders,
            None,
            &options,
        )
        .map(|(most, (read, _, _))| (most, read))
        .map_err(|error| error.to_string())
    });
    assert!(
        found
            .iter()
            .all(|scaled| matches!(*scaled, Ok((most, read)) if (1..=most).contains(&read))),
        "the most bytes to read, then bytes read, beside a null DefaultRGB, behind a dictionary in colour, behind \
         each form's own, then of shadings given directly {found:?}"
    );
}

/// Turning grey [`contents_file`] of [`SHARED_PAGES`] pages sharing one Contents array of [`SHARED_STREAMS`] streams
/// under a decoded limit of [`SHARED_LIMIT`] succeeds.
///
/// It holds no more than [`SHARED_BOUND`] beyond what a plain save holds: each stream is drawn alike on every page
/// (ISO 32000-2:2020, 7.7.3.3, 7.8.2, 10.4.2.2).
#[test]
fn gray_shared_contents_is_bounded() {
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    limited_within(
        contents_file(SHARED_PAGES, SHARED_STREAMS),
        SHARED_LIMIT,
        &options,
        SHARED_BOUND,
        Ok(()),
    );
}

/// Turning grey [`contents_file`] of [`SHARED_PAGES`] pages sharing [`SHARED_STREAMS`] streams reports progress as it
/// changes them.
///
/// Between two reports it reads at most twice what a plain save reads in all (ISO 32000-2:2020, 7.7.3.3, 7.8.2,
/// 10.4.2.2).
///
/// # Panics
///
/// If the file cannot be made or saved, or the grey save reads more between two reports than twice what a plain save
/// reads in all.
#[test]
fn gray_shared_contents_reports_progress() {
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    let found = contents_file(SHARED_PAGES, SHARED_STREAMS)
        .and_then(|file| {
            Ok((
                save_reads(&file, None, &SaveOptions::default())?,
                save_progress(&file, None, &options)?,
            ))
        })
        .map_err(|error| error.to_string());
    assert!(
        matches!(found, Ok((plain, (_, most, _))) if most <= plain.saturating_mul(2)),
        "bytes read plain, then grey, the most between reports and the reports {found:?}"
    );
}

/// Turning grey [`shared_glyph_resources_file`] under a decoded limit of [`CACHE_LIMIT`] succeeds holding no more than
/// [`CACHE_BOUND`] beyond what a plain save holds.
///
/// What it keeps of each font holds the resources its glyph read, so it costs what they hold (ISO 32000-2:2020, 7.8.3,
/// 8.6.6.4, 9.6.4).
#[test]
fn gray_shared_glyph_resources_are_bounded() {
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    limited_within(
        shared_glyph_resources_file(),
        CACHE_LIMIT,
        &options,
        CACHE_BOUND,
        Ok(()),
    );
}

/// Turning grey [`shared_images_file`] with its `CalRGB` space the `DefaultRGB` reads no more than with that space
/// named otherwise and the file once more.
///
/// Whether the images its pages share stay in colour, and so whether the default stays, is learnt once for their one
/// dictionary, not again for each page (ISO 32000-2:2020, 8.6.5.6, 10.4.2.2).
///
/// # Panics
///
/// If a file cannot be made or saved, or the `DefaultRGB` one reads more than the other and its length.
#[test]
fn gray_shared_images_are_read_once() {
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    let found = shared_images_file("DefaultRGB")
        .and_then(|defaulted| {
            let named = shared_images_file("CS0")?;
            Ok((
                save_reads(&defaulted, None, &options)?,
                save_reads(&named, None, &options)?,
                u64::try_from(named.len())?,
            ))
        })
        .map_err(|error| error.to_string());
    assert!(
        matches!(found, Ok((defaulted, named, length)) if (1..=named.saturating_add(length)).contains(&defaulted)),
        "bytes read {found:?}"
    );
}

/// Turning grey a page whose [`STREAMS`] small content streams each begin under the [`DEPTH`] graphics states its first
/// saves holds no more than [`GRAY_BOUND`] (ISO 32000-2:2020, 7.8.2, 8.4.2, 10.4.2.2).
#[test]
fn gray_streams_are_bounded() {
    grey_within(Ok(deep_states_file()), GRAY_BOUND);
}

/// Turning grey [`tinted_forms_file`] whose colour is chosen once, in a tint of [`LARGE_TINT_SAMPLES`] samples, under
/// [`TINTED_LIMIT`] is bounded.
///
/// The tint is kept within the limit and its caches (ISO 32000-2:2020, 7.10.2, 8.6.6.4, 8.10.1, 10.4.2.2).
#[test]
fn gray_tinted_forms_near_limit_reads_are_bounded() {
    tinted_forms_within(LARGE_TINT_SAMPLES, Colouring::Once, Some(TINTED_LIMIT));
}

/// Turning grey [`tinted_forms_file`] whose colour is chosen once, in a tint of [`TINT_SAMPLES`] samples, is bounded
/// (ISO 32000-2:2020, 7.10.2, 8.6.6.4, 8.10.1, 10.4.2.2).
#[test]
fn gray_tinted_forms_reads_are_bounded() {
    tinted_forms_within(TINT_SAMPLES, Colouring::Once, None);
}

/// Turning grey [`tinted_forms_file`] whose space and tint are chosen before each form, in a tint of
/// [`LARGE_TINT_SAMPLES`] samples, is bounded (ISO 32000-2:2020, 7.10.2, 8.6.6.4, 8.6.8, 8.10.1, 10.4.2.2).
#[test]
fn gray_tinted_forms_spaces_reads_are_bounded() {
    tinted_forms_within(LARGE_TINT_SAMPLES, Colouring::Space, None);
}

/// Turning grey [`tinted_forms_file`] whose space is chosen once and a tint before each form, in a tint of
/// [`LARGE_TINT_SAMPLES`] samples, is bounded (ISO 32000-2:2020, 7.10.2, 8.6.6.4, 8.6.8, 8.10.1, 10.4.2.2).
#[test]
fn gray_tinted_forms_tints_reads_are_bounded() {
    tinted_forms_within(LARGE_TINT_SAMPLES, Colouring::Tint, None);
}

/// Turning grey [`twice_named_file`] under a decoded limit of [`CACHE_LIMIT`] succeeds holding no more than
/// [`CACHE_BOUND`] beyond what a plain save holds.
///
/// What it keeps of a space read by its second name holds the tint function read by its first, so it costs what that
/// function holds (ISO 32000-2:2020, 7.10.2, 8.6.6.4, 8.10.1).
#[test]
fn gray_twice_named_spaces_are_bounded() {
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    limited_within(
        twice_named_file(),
        CACHE_LIMIT,
        &options,
        CACHE_BOUND,
        Ok(()),
    );
}

/// Turning grey [`two_forms_file`] under [`TWO_LIMIT`], at which its page renders, succeeds holding no more than
/// [`TWO_BOUND`] beyond what a plain save holds.
///
/// Like the render, it holds one form's resources at a time, though both list the image (ISO 32000-2:2020, 7.8.3,
/// 8.6.5.6, 8.9.5, 8.10.1, 10.4.2.2).
///
/// # Panics
///
/// If the file cannot be made, its page does not render under [`TWO_LIMIT`], or as [`limited_within`].
#[test]
fn gray_two_forms_are_bounded() {
    let file = two_forms_file().map_err(|error| error.to_string());
    let drawn = file.clone().map(|bytes| rendered(bytes, TWO_LIMIT));
    assert_eq!(drawn, Ok(Ok(())), "render");
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    limited_within(
        file.map_err(Into::into),
        TWO_LIMIT,
        &options,
        TWO_BOUND,
        Ok(()),
    );
}

/// Asserts that under a decoded limit of `limit` every page of the corpus file `name` renders, a plain save succeeds,
/// and turning grey succeeds.
///
/// Turning grey reads and allocates beyond the plain save at most [`RENDER_TIMES`] times what the render does.
///
/// # Panics
///
/// If the file cannot be read, the render or a save fails, or turning grey passes its bound.
fn gray_within_render(name: &str, limit: u64) {
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    let [drawn, plain, gray] = [None, Some(&SaveOptions::default()), Some(&options)]
        .map(|chosen| spent(name, limit, chosen).map_err(|error| error.to_string()));
    assert!(matches!(drawn, Ok((Ok(()), _, _))), "render {drawn:?}");
    assert!(matches!(plain, Ok((Ok(()), _, _))), "plain save {plain:?}");
    let (drawn_read, drawn_bytes) = drawn.map_or((0, 0), |(_, read, bytes)| (read, bytes));
    let (plain_read, plain_bytes) = plain.map_or((0, 0), |(_, read, bytes)| (read, bytes));
    let read_most = plain_read.saturating_add(drawn_read.saturating_mul(u64::from(RENDER_TIMES)));
    let bytes_most =
        plain_bytes.saturating_add(drawn_bytes.saturating_mul(usize::from(RENDER_TIMES)));
    assert!(
        matches!(gray, Ok((Ok(()), read, bytes)) if read <= read_most && bytes <= bytes_most),
        "render read {drawn_read}, allocated {drawn_bytes}; plain save {plain_read}, {plain_bytes}; grey {gray:?}"
    );
}

/// The bytes turning grey `made` allocates, where it works, and how often `name` is in what that writes.
///
/// # Errors
///
/// When `made` is an error, or opening, saving or taking the output fails.
fn grey_allocated(made: Made<Vec<u8>>, name: &[u8]) -> Made<(usize, usize)> {
    let mut source = BytesSourceOptions::default();
    source.bytes = Arc::new(made?);
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    let (saved, bytes) = allocated(|| -> Result<(), PdfError> {
        let document =
            Document::open(&Source::from_bytes(&source)?, None, &OpenOptions::default())?;
        drop(document.save(&dropped()?, None, &options)?);
        Ok(())
    });
    saved?;
    let document = Document::open(&Source::from_bytes(&source)?, None, &OpenOptions::default())?;
    let sink = kept()?;
    drop(document.save(&sink, None, &options)?);
    let written = sink.take_bytes()?;
    let named = written
        .windows(name.len())
        .filter(|found| *found == name)
        .count();
    Ok((bytes, named))
}

/// Opens `file`, with a decoded limit of `limit` where given, and turns it grey, the output dropped: the bytes
/// allocated.
///
/// # Errors
///
/// When the policy, opening or saving fails.
fn grey_allocations(file: Vec<u8>, limit: Option<u64>) -> Made<usize> {
    let mut source = BytesSourceOptions::default();
    source.bytes = Arc::new(file);
    let policy = limit.map(policy).transpose()?;
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    let (saved, bytes) = allocated(|| -> Result<(), PdfError> {
        let document = Document::open(
            &Source::from_bytes(&source)?,
            policy.as_ref(),
            &OpenOptions::default(),
        )?;
        drop(document.save(&dropped()?, None, &options)?);
        Ok(())
    });
    saved?;
    Ok(bytes)
}

/// The bytes turning grey the files `made` makes of a quarter of `many` parts and of `many` allocates, with a
/// decoded limit of `limit` where given.
///
/// # Errors
///
/// When `made` or turning grey fails.
fn grey_scaled<F>(made: F, many: usize, limit: Option<u64>) -> Made<(usize, usize)>
where
    F: Fn(usize) -> Made<Vec<u8>>,
{
    Ok((
        grey_allocations(made(many.checked_div(4).unwrap_or_default())?, limit)?,
        grey_allocations(made(many)?, limit)?,
    ))
}

/// Asserts that saving `file` with every colour grey succeeds holding no more than `bound` bytes at once.
///
/// # Panics
///
/// If `file` or the save fails, or the peak is 0 or past `bound`.
fn grey_within(file: Made<Vec<u8>>, bound: usize) {
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    let found = file
        .map_err(|error| error.to_string())
        .map(|bytes| saved_peak(bytes, &options, kept));
    assert!(matches!(&found, Ok((Ok(()), _))), "outcome {found:?}");
    let top = found.map_or(0, |(_, bytes)| bytes);
    assert!((1..=bound).contains(&top), "peak {top} bytes");
}

/// A file of one page drawing an inline 8-bit Separation image of [`HELD_INLINE`] zeros in a deflated content stream
/// (ISO 32000-2:2020, 8.6.6.4, 8.9.7).
///
/// # Errors
///
/// Never in practice: on a number out of range.
fn held_inline_file() -> Made<Vec<u8>> {
    let mut content = b"q 100 0 0 100 0 0 cm BI /W 2048 /H 3072 /CS /CS0 /BPC 8 ID ".to_vec();
    content.resize(content.len().saturating_add(HELD_INLINE), 0);
    content.extend_from_slice(b"\nEI Q");
    let data = zlib(&content)?;
    let space = "/Separation /Spot /DeviceRGB << /FunctionType 2 /Domain [0 1] /C0 [1 0 0] /C1 [0 0 1] /N 1 >>";
    Ok(pdf::file("2.0", "\r\n", &[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources << /ColorSpace << /CS0 [{space}] >> >> \
             /Contents 4 0 R >>"
        )
        .into_bytes(),
        [
            format!("<< /Length {} /Filter /FlateDecode >>\nstream\n", data.len()).as_bytes(),
            &data,
            b"\nendstream",
        ]
        .concat(),
    ]))
}

/// A file of [`SPACE_PAGES`] pages, each choosing by one content stream they share the `DeviceRGB` space its own colour
/// space dictionary names beside an array of [`SPACE_NUMBERS`] numbers.
///
/// Each then draws one form they share that fills in it (ISO 32000-2:2020, 7.8.3, 8.6.8, 8.10.1).
///
/// # Errors
///
/// Never: writing to a `String` does not fail.
fn held_spaces_file() -> Made<Vec<u8>> {
    let (content, form) = ("/CS0 cs /Fm Do", "1 0 0 sc 0 0 10 10 re f");
    let numbers = vec!["0"; SPACE_NUMBERS].join(" ");
    let mut kids = String::new();
    let mut leaves = Vec::new();
    for page in (5_usize..).step_by(2).take(SPACE_PAGES) {
        write!(kids, " {page} 0 R")?;
        leaves.push(
            format!(
                "<< /Type /Page /Parent 2 0 R /Contents 4 0 R /Resources << /ColorSpace {} 0 R /XObject << /Fm 3 0 R \
                 >> >> >>",
                page.saturating_add(1)
            )
            .into_bytes(),
        );
        leaves.push(format!("<< /CS0 /DeviceRGB /Numbers [{numbers}] >>").into_bytes());
    }
    let mut bodies = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        format!("<< /Type /Pages /Kids [{kids} ] /Count {SPACE_PAGES} /MediaBox [0 0 20 20] >>").into_bytes(),
        format!(
            "<< /Type /XObject /Subtype /Form /BBox [0 0 20 20] /Resources << >> /Length {} >>\nstream\n\
             {form}\nendstream",
            form.len()
        )
        .into_bytes(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()).into_bytes(),
    ];
    bodies.extend(leaves);
    Ok(pdf::file("2.0", "\r\n", &bodies))
}

/// A file of [`LOOKUPS_HELD_STREAMS`] pages, each the second member of its own Flate object stream after a string of
/// [`LOOKUPS_HELD_PAD`] bytes, behind a cross-reference stream (ISO 32000-2:2020, 7.5.7, 7.5.8).
///
/// # Errors
///
/// Never in practice: on a number out of range.
fn held_streams_file() -> Made<Vec<u8>> {
    let mut kids = String::new();
    let mut plain = Vec::new();
    let mut packed = Vec::new();
    for (index, container) in (0..LOOKUPS_HELD_STREAMS).zip(10_usize..) {
        let pad = index.saturating_mul(2).saturating_add(100);
        let page = pad.saturating_add(1);
        write!(kids, " {page} 0 R")?;
        let string = [b"(".as_slice(), &vec![b'x'; LOOKUPS_HELD_PAD], b")\n"].concat();
        let head = format!("{pad} 0 {page} {}\n", string.len());
        let data = zlib(
            &[
                head.as_bytes(),
                &string,
                b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 10 10] >>",
            ]
            .concat(),
        )?;
        plain.push((
            u32::try_from(container)?,
            [
                format!(
                    "<< /Type /ObjStm /N 2 /First {} /Filter /FlateDecode /Length {} >>\nstream\n",
                    head.len(),
                    data.len()
                )
                .as_bytes(),
                &data,
                b"\nendstream",
            ]
            .concat(),
        ));
        packed.extend([(pad, container, 0), (page, container, 1)]);
    }
    plain.extend([
        (1, b"<< /Type /Catalog /Pages 2 0 R >>".to_vec()),
        (
            2,
            format!("<< /Type /Pages /Kids [{kids} ] /Count {LOOKUPS_HELD_STREAMS} >>")
                .into_bytes(),
        ),
    ]);
    cross_referenced(
        plain,
        &packed,
        LOOKUPS_HELD_STREAMS.saturating_mul(2).saturating_add(101),
    )
}

/// A file of [`HELD_PAGES`] pages, each filling in a Separation space its own resources name, whose tint is a sampled
/// function of [`HELD_SAMPLES`] RGB samples.
///
/// Each fills by a form they share where `form`, else by a content stream they share after their own (ISO 32000-2:2020,
/// 7.8.2, 7.10.2, 8.6.6.4, 8.10.1).
///
/// # Errors
///
/// Never in practice: on a number out of range.
fn held_tints_file(form: bool) -> Made<Vec<u8>> {
    let shared = "0 0 10 10 re f";
    let head = if form {
        "/Type /XObject /Subtype /Form /BBox [0 0 20 20] /Resources << >> "
    } else {
        ""
    };
    let (drawn, forms) = if form {
        ("/CS0 cs 0.5 sc /Fm Do", " /XObject << /Fm 3 0 R >>")
    } else {
        ("/CS0 cs 0.5 sc", "")
    };
    let mut kids = String::new();
    let mut leaves = Vec::new();
    for (index, page) in (4_usize..).step_by(3).take(HELD_PAGES).enumerate() {
        let (content, function) = (page.saturating_add(1), page.saturating_add(2));
        write!(kids, " {page} 0 R")?;
        let contents = if form {
            format!("{content} 0 R")
        } else {
            format!("[{content} 0 R 3 0 R]")
        };
        leaves.push(
            format!(
                "<< /Type /Page /Parent 2 0 R /Contents {contents} /Resources << /ColorSpace << /CS0 [/Separation \
                 /S{index} /DeviceRGB {function} 0 R] >>{forms} >> >>"
            )
            .into_bytes(),
        );
        leaves.push(
            format!("<< /Length {} >>\nstream\n{drawn}\nendstream", drawn.len()).into_bytes(),
        );
        let samples = zlib(&vec![u8::try_from(index)?; HELD_SAMPLES.saturating_mul(3)])?;
        leaves.push(
            [
                format!(
                    "<< /FunctionType 0 /Domain [0 1] /Range [0 1 0 1 0 1] /Size [{HELD_SAMPLES}] /BitsPerSample 8 \
                     /Filter /FlateDecode /Length {} >>\nstream\n",
                    samples.len()
                )
                .as_bytes(),
                &samples,
                b"\nendstream",
            ]
            .concat(),
        );
    }
    let mut bodies = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        format!("<< /Type /Pages /Kids [{kids} ] /Count {HELD_PAGES} /MediaBox [0 0 20 20] >>")
            .into_bytes(),
        format!(
            "<< {head}/Length {} >>\nstream\n{shared}\nendstream",
            shared.len()
        )
        .into_bytes(),
    ];
    bodies.extend(leaves);
    Ok(pdf::file("2.0", "\r\n", &bodies))
}

/// A file of [`TREES`] pages, each drawing, in content an optional content group that is off hides, its own chain of
/// [`CHAIN`] forms.
///
/// Each form but the last draws the next under a tiling pattern and under a shading pattern given directly
/// (ISO 32000-2:2020, 8.7.3.1, 8.7.4.2, 8.10.1, 8.11.3.2, 8.11.4.3).
fn hidden_tree_file() -> Vec<u8> {
    let stream = |entries: &str, data: &str| {
        format!(
            "<< {entries}/Length {} >>\nstream\n{data}\nendstream",
            data.len()
        )
        .into_bytes()
    };
    let form = "/Type /XObject /Subtype /Form /BBox [0 0 100 100] /Resources";
    let shading = "<< /PatternType 2 /Shading << /ShadingType 2 /ColorSpace /DeviceRGB /Coords [0 0 1 0] /Function \
                   << /FunctionType 2 /Domain [0 1] /C0 [1 0 0] /C1 [0 0 1] /N 1 >> >> >>";
    let kids = (6_usize..)
        .step_by(CHAIN.saturating_add(1))
        .take(TREES)
        .map(|page| format!("{page} 0 R"))
        .collect::<Vec<_>>()
        .join(" ");
    let mut bodies = vec![
        b"<< /Type /Catalog /Pages 2 0 R /OCProperties << /OCGs [3 0 R] /D << /OFF [3 0 R] >> >> >>".to_vec(),
        format!("<< /Type /Pages /Kids [{kids}] /Count {TREES} >>").into_bytes(),
        b"<< /Type /OCG /Name (L) >>".to_vec(),
        stream(
            "/PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 1 1] /XStep 1 /YStep 1 /Resources << >> ",
            "1 0 0 rg 0 0 1 1 re f",
        ),
        stream("", "/Pattern cs /A scn /OC /L BDC /X Do EMC"),
    ];
    for _ in 0..TREES {
        let first = bodies.len().saturating_add(2);
        bodies.push(
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources << /Pattern << /A 4 0 R >> \
                 /XObject << /X {first} 0 R >> /Properties << /L 3 0 R >> >> /Contents 5 0 R >>"
            )
            .into_bytes(),
        );
        for _ in 1..CHAIN {
            let next = bodies.len().saturating_add(2);
            bodies.push(stream(
                &format!("{form} << /Pattern << /A 4 0 R /B {shading} >> /XObject << /X {next} 0 R >> >> "),
                "q /Pattern cs /A scn /X Do Q q /Pattern cs /B scn /X Do Q",
            ));
        }
        bodies.push(stream(&format!("{form} << >> "), "0 0 1 rg 0 0 1 1 re f"));
    }
    pdf::file("2.0", "\r\n", &bodies)
}

/// A file of two pages, each listing in resources of its own axial shadings, each of a calculator function of its own,
/// a sine of at least 100 periods.
///
/// On the first, [`FILL_SHADINGS`] given indirectly in `DeviceRGB`, whose greys are programs together over what
/// [`INLINE_LIMIT`] lets turning grey hold to write once; on the second, under two more page tree nodes so that it is
/// reached after them, `count` given directly in `DeviceRGB`, or where `sampled` in a `CalRGB` space, whose greys are
/// samples, which then each page paints (ISO 32000-2:2020, 7.7.3, 7.10.5, 8.6.5.3, 8.7.4.5.3).
///
/// # Errors
///
/// Never: writing to a `String` does not fail.
fn inline_functions_file(count: usize, sampled: bool) -> Made<Vec<u8>> {
    let shading = |space: &str, function: usize| {
        format!("<</ShadingType 2/ColorSpace {space}/Coords[0 0 1 0]/Function {function} 0 R>>")
    };
    let listed_first = FILL_SHADINGS.saturating_mul(2).saturating_add(10);
    let (mut filled, mut fills) = (String::new(), String::new());
    let mut bodies = Vec::new();
    for index in 0..FILL_SHADINGS {
        let number = index.saturating_mul(2).saturating_add(10);
        write!(filled, "/F{index} {number} 0 R")?;
        write!(fills, "/F{index} sh ")?;
        bodies.push(shading("/DeviceRGB", number.saturating_add(1)).into_bytes());
        bodies.push(program(index));
    }
    let space = if sampled { "9 0 R" } else { "/DeviceRGB" };
    let (mut listed, mut paints) = (String::new(), String::new());
    for index in 0..count {
        write!(
            listed,
            "/S{index}{}",
            shading(space, listed_first.saturating_add(index))
        )?;
        write!(paints, "/S{index} sh ")?;
        bodies.push(program(FILL_SHADINGS.saturating_add(index)));
    }
    let contents = listed_first.saturating_add(count);
    let painted = |page: usize| {
        if sampled {
            format!(" /Contents {} 0 R", contents.saturating_add(page))
        } else {
            String::new()
        }
    };
    for content in [fills, paints].iter().filter(|_| sampled) {
        bodies.push(
            format!(
                "<< /Length {} >>\nstream\n{content}\nendstream",
                content.len()
            )
            .into_bytes(),
        );
    }
    let first = [
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R 5 0 R] /Count 2 >>".to_vec(),
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 1 1]{} /Resources << /Shading 4 0 R >> >>",
            painted(0)
        )
        .into_bytes(),
        format!("<<{filled}>>").into_bytes(),
        b"<< /Type /Pages /Parent 2 0 R /Kids [6 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Pages /Parent 5 0 R /Kids [7 0 R] /Count 1 >>".to_vec(),
        format!(
            "<< /Type /Page /Parent 6 0 R /MediaBox [0 0 1 1]{} /Resources << /Shading 8 0 R >> >>",
            painted(1)
        )
        .into_bytes(),
        format!("<<{listed}>>").into_bytes(),
        b"[/CalRGB << /WhitePoint [0.9505 1 1.089] /Gamma [2.2 2.2 2.2] >>]".to_vec(),
    ];
    Ok(pdf::file("2.0", "\r\n", &[first.to_vec(), bodies].concat()))
}

/// A file of one page drawing an inline 1-bit Separation image of [`SIDE`] x [`SIDE`] zeros, deflated (ISO 32000-2:2020,
/// 8.6.6.4, 8.9.7).
///
/// # Errors
///
/// Never in practice: on a number out of range.
fn inline_image_file() -> Made<Vec<u8>> {
    let bytes = SIDE.saturating_mul(SIDE).checked_div(8).ok_or("a size")?;
    let data = zlib(&vec![0_u8; bytes])?;
    let mut content = format!(
        "q 100 0 0 100 0 0 cm BI /W {SIDE} /H {SIDE} /CS /CS0 /BPC 1 /F /Fl /L {} ID ",
        data.len()
    )
    .into_bytes();
    content.extend(data);
    content.extend_from_slice(b"\nEI Q");
    let space = "/Separation /Spot /DeviceRGB << /FunctionType 2 /Domain [0 1] /C0 [1 1 1] /C1 [0.2 0.4 0.8] /N 1 >>";
    Ok(pdf::file("2.0", "\r\n", &[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources << /ColorSpace << /CS0 [{space}] >> >> \
             /Contents 4 0 R >>"
        )
        .into_bytes(),
        [
            format!("<< /Length {} >>\nstream\n", content.len()).as_bytes(),
            &content,
            b"\nendstream",
        ]
        .concat(),
    ]))
}

/// `value` as a CFF integer of 5 bytes, operator 29, its highest byte first (TN 5176, 4).
///
/// # Errors
///
/// If `value` passes `u32::MAX`.
fn integer(value: usize) -> Made<Vec<u8>> {
    let wide = u32::try_from(value)?;
    let byte = |shift: u32| u8::try_from(wide.wrapping_shr(shift) & 0xFF);
    Ok(vec![29, byte(24)?, byte(16)?, byte(8)?, byte(0)?])
}

/// A file of one page that draws a form, or with `glyph` shows the glyph of a Type 3 font, whose own resources give
/// directly a `Shading` dictionary of [`INTENT_SHADINGS`] axial shadings.
///
/// The shadings are in `DeviceRGB` given directly, sharing one function, and the form or glyph paints each after
/// setting the rendering intent `Perceptual` (ISO 32000-2:2020, 7.8.3, 8.6.5.8, 8.7.4.5.3, 8.10.1, 9.6.4).
///
/// # Errors
///
/// Never: writing to a `String` does not fail.
fn intent_shadings_file(glyph: bool) -> Made<Vec<u8>> {
    let mut listed = String::new();
    let mut content = String::from(if glyph { "1 0 d0 " } else { "" });
    content.push_str("/Perceptual ri 0 0 1 1 re W n");
    for index in 0..INTENT_SHADINGS {
        write!(
            listed,
            "/a{index}<</ShadingType 2/ColorSpace/DeviceRGB/Coords[0 0 1 0]/Function 6 0 R>>"
        )?;
        write!(content, " /a{index} sh")?;
    }
    let resources = format!("/Resources << /Shading <<{listed}>> >>");
    let painting = |entries: &str| {
        format!(
            "<< {entries}/Length {} >>\nstream\n{content}\nendstream",
            content.len()
        )
        .into_bytes()
    };
    let (listing, shown, holder) = if glyph {
        (
            "/Font << /F 5 0 R >>",
            "BT /F 1 Tf <00> Tj ET",
            format!(
                "<< /Type /Font /Subtype /Type3 /FontBBox [0 0 1 1] /FontMatrix [1 0 0 1 0 0] /CharProcs << /g 7 0 R >> \
                 /Encoding << /Type /Encoding /Differences [0 /g] >> /FirstChar 0 /LastChar 0 /Widths [1] {resources} >>"
            )
            .into_bytes(),
        )
    } else {
        (
            "/XObject << /F 5 0 R >>",
            "/F Do",
            painting(&format!(
                "/Type /XObject /Subtype /Form /BBox [0 0 1 1] {resources} "
            )),
        )
    };
    let mut bodies = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 1 1] /Contents 4 0 R /Resources << {listing} >> >>")
            .into_bytes(),
        format!("<< /Length {} >>\nstream\n{shown}\nendstream", shown.len()).into_bytes(),
        holder,
        b"<< /FunctionType 2 /Domain [0 1] /C0 [1 0 0] /C1 [0 0 1] /N 1 >>".to_vec(),
    ];
    if glyph {
        bodies.push(painting(""));
    }
    Ok(pdf::file("2.0", "\r\n", &bodies))
}

/// A sink holding the output in memory.
///
/// # Errors
///
/// Never: [`Sink::in_memory`] does not fail.
fn kept() -> Result<Sink, PdfError> {
    Sink::in_memory(&MemorySinkOptions::default())
}

/// A file of one page whose Resources, then indirect Contents array of [`KEPT_REFERENCES`] references to one content
/// stream, follow its catalog, page tree, page and [`KEPT_PAD`] spaces.
///
/// All are members of one Flate object stream, behind a cross-reference stream (ISO 32000-2:2020, 7.5.7, 7.5.8, 7.8.2).
///
/// # Errors
///
/// If the object stream decodes to [`KEPT_LIMIT`] bytes or more, or on a number out of range.
fn kept_contents_file() -> Made<Vec<u8>> {
    let content = "0 0 1 rg 1 1 2 2 re f";
    let members = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources 4 0 R /Contents 5 0 R >>"
            .to_owned(),
        "<< /ExtGState << >> >>".to_owned(),
        format!("[{} ]", " 7 0 R".repeat(KEPT_REFERENCES)),
    ];
    let (mut offsets, mut texts, mut packed) = (String::new(), String::new(), Vec::new());
    for (index, (number, member)) in (0_u16..).zip((1_usize..).zip(&members)) {
        if number == 4 {
            texts.push_str(&" ".repeat(KEPT_PAD));
        }
        write!(offsets, "{number} {} ", texts.len())?;
        writeln!(texts, "{member}")?;
        packed.push((number, 6, index));
    }
    let text = format!("{offsets}{texts}");
    if u64::try_from(text.len())? >= KEPT_LIMIT {
        return Err("an object stream past the limit".into());
    }
    let data = zlib(text.as_bytes())?;
    cross_referenced(
        vec![
            (
                6,
                [
                    format!(
                        "<< /Type /ObjStm /N {} /First {} /Filter /FlateDecode /Length {} >>\nstream\n",
                        members.len(),
                        offsets.len(),
                        data.len()
                    )
                    .as_bytes(),
                    &data,
                    b"\nendstream",
                ]
                .concat(),
            ),
            (
                7,
                format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()).into_bytes(),
            ),
        ],
        &packed,
        9,
    )
}

/// A file of one page listing [`LINKS_COUNT`] link annotations, behind an unfiltered cross-reference stream of
/// [`XREF_SIZE`] entries (ISO 32000-2:2020, 7.5.8, 12.5.6.5).
///
/// # Errors
///
/// Never in practice: on a number out of range.
fn large_xref_file() -> Made<Vec<u8>> {
    let mut annots = String::new();
    let mut plain = vec![
        (1_u32, b"<< /Type /Catalog /Pages 2 0 R >>".to_vec()),
        (2, b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec()),
    ];
    for (index, number) in (4_u32..).take(LINKS_COUNT).enumerate() {
        write!(annots, " {number} 0 R")?;
        plain.push((
            number,
            format!(
                "<< /Type /Annot /Subtype /Link /Rect [{index} 0 {} 1] >>",
                index.saturating_add(1)
            )
            .into_bytes(),
        ));
    }
    plain.insert(
        2,
        (
            3,
            format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Annots [{annots} ] >>")
                .into_bytes(),
        ),
    );
    cross_referenced(plain, &[], XREF_SIZE)
}

/// A file of one page drawing a Type 3 glyph in [`LEADING_USES`] fill colours, each after its own `Tf`.
///
/// The font's dictionary also lists [`LEADING`] objects that refer to its `CharProcs` (ISO 32000-2:2020, 7.3.10,
/// 9.6.4).
///
/// # Errors
///
/// Never: writing to a `String` does not fail.
fn leading_file() -> Made<Vec<u8>> {
    let mut content = String::from("BT\n");
    for index in 0..LEADING_USES {
        writeln!(content, "/F1 1 Tf {index} 0 0 rg (a) Tj")?;
    }
    content.push_str("ET");
    let mut array = String::new();
    for number in (8_usize..).take(LEADING) {
        write!(array, " {number} 0 R")?;
    }
    let mut bodies = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 100 100] >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".to_vec(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()).into_bytes(),
        format!(
            "<< /Type /Font /Subtype /Type3 /FontBBox [0 0 1 1] /FontMatrix [1 0 0 1 0 0] /CharProcs 6 0 R \
             /Encoding << /Differences [97 /a] >> /FirstChar 97 /LastChar 97 /Widths [1] /J [{array} ] >>"
        )
        .into_bytes(),
        b"<< /a 7 0 R >>".to_vec(),
        b"<< /Length 19 >>\nstream\n0 0 d0 0 0 1 1 re f\nendstream".to_vec(),
    ];
    bodies.extend(iter::repeat_n(b"<< /X 6 0 R >>".to_vec(), LEADING));
    Ok(pdf::file("2.0", "\r\n", &bodies))
}

/// Opens `file` with a decoded limit of `limit` and saves it with `options`, dropping the output: the outcome and the
/// most bytes held allocated at once.
fn limited_peak(
    file: Vec<u8>,
    limit: u64,
    options: &SaveOptions,
) -> (Result<(), ErrorCode>, usize) {
    let mut source = BytesSourceOptions::default();
    source.bytes = Arc::new(file);
    peak(|| {
        let attempt = || -> Result<(), PdfError> {
            let document = Document::open(
                &Source::from_bytes(&source)?,
                Some(&policy(limit)?),
                &OpenOptions::default(),
            )?;
            drop(document.save(&dropped()?, None, options)?);
            Ok(())
        };
        attempt().map_err(|error| error.code())
    })
}

/// Opens `file` with a decoded limit of [`PATH_LIMIT`] and saves it to memory with `options`.
///
/// # Errors
///
/// When opening or saving fails, as with [`ErrorCode::LimitExceeded`] past [`PATH_LIMIT`].
fn limited_save(file: &[u8], options: &SaveOptions) -> Result<(), PdfError> {
    let mut source = BytesSourceOptions::default();
    source.bytes = Arc::new(file.to_vec());
    let document = Document::open(
        &Source::from_bytes(&source)?,
        Some(&policy(PATH_LIMIT)?),
        &OpenOptions::default(),
    )?;
    drop(document.save(&kept()?, None, options)?);
    Ok(())
}

/// Asserts that saving the file `made` with `options` under a decoded limit of `limit` ends in `outcome` holding no
/// more than `bound` bytes at once beyond what a plain save under it holds.
///
/// The plain save succeeds, and both drop their output.
///
/// # Panics
///
/// If `made` or the plain save fails, the save ends other than in `outcome`, or its peak is 0 or more than `bound` past
/// the plain one.
fn limited_within(
    made: Made<Vec<u8>>,
    limit: u64,
    options: &SaveOptions,
    bound: usize,
    outcome: Result<(), ErrorCode>,
) {
    let found = made.map_err(|error| error.to_string()).map(|file| {
        (
            limited_peak(file.clone(), limit, &SaveOptions::default()),
            limited_peak(file, limit, options),
        )
    });
    assert!(
        matches!(&found, Ok(((Ok(()), _), (ended, _))) if *ended == outcome),
        "outcome {found:?}"
    );
    let (plain, optimized) = found.map_or((0, 0), |((_, before), (_, after))| (before, after));
    assert!(
        (1..=plain.saturating_add(bound)).contains(&optimized),
        "peaks {plain} bytes plain, {optimized} optimized"
    );
}

/// The start of a PDF 1.7 file of one page listing [`LINKS_COUNT`] link annotations, objects `first` on, and each
/// object's number and offset (ISO 32000-2:2020, 12.5.6.5).
///
/// # Errors
///
/// Never: writing to a `String` does not fail.
fn linked_page(first: usize) -> Made<Placed> {
    let mut file = b"%PDF-1.7\n".to_vec();
    let mut used = Vec::new();
    let mut annots = String::new();
    let mut objects = vec![
        (1, String::from("<< /Type /Catalog /Pages 2 0 R >>")),
        (2, String::from("<< /Type /Pages /Kids [3 0 R] /Count 1 >>")),
    ];
    for (index, number) in (first..).take(LINKS_COUNT).enumerate() {
        write!(annots, " {number} 0 R")?;
        objects.push((
            number,
            format!(
                "<< /Type /Annot /Subtype /Link /Rect [{index} 0 {} 1] >>",
                index.saturating_add(1)
            ),
        ));
    }
    objects.push((
        3,
        format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Annots [{annots} ] >>"),
    ));
    for (number, body) in objects {
        used.push((number, file.len()));
        file.extend_from_slice(format!("{number} 0 obj\n{body}\nendobj\n").as_bytes());
    }
    Ok((file, used))
}

/// A file of two pages, each filling in one of the [`LISTED`] `DeviceRGB` spaces, graphics state parameter
/// dictionaries, forms and shading patterns its own resources name.
///
/// Each category is one object, its forms one form and its patterns one pattern (ISO 32000-2:2020, 7.8.3, 8.4.5,
/// 8.7.4.2, 8.10.1).
///
/// # Errors
///
/// Never: writing to a `String` does not fail.
fn listed_file() -> Made<Vec<u8>> {
    let fill = "0 0 5 5 re f";
    let content =
        "/C0 cs 0.5 0.2 0.1 sc /G0 gs /X0 Do 0 0 10 10 re f /Pattern cs /P0 scn 20 20 10 10 re f";
    let mut bodies = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [5 0 R 12 0 R] /Count 2 >>".to_vec(),
        format!(
            "<< /Type /XObject /Subtype /Form /BBox [0 0 10 10] /Length {} >>\nstream\n{fill}\nendstream",
            fill.len()
        )
        .into_bytes(),
        b"<< /PatternType 2 /Shading << /ShadingType 2 /ColorSpace /DeviceRGB /Coords [0 0 10 0] /Function << \
          /FunctionType 2 /Domain [0 1] /C0 [1 0 0] /C1 [0 0 1] /N 1 >> >> >>"
            .to_vec(),
    ];
    for (page, first) in [(5_usize, 0), (12, 1)] {
        let (mut spaces, mut states, mut forms, mut patterns) =
            (String::new(), String::new(), String::new(), String::new());
        for (index, width) in (0..LISTED).zip((0_u8..7).cycle().skip(first)) {
            write!(spaces, " /C{index} /DeviceRGB")?;
            write!(states, " /G{index} << /LW {width} >>")?;
            write!(forms, " /X{index} 3 0 R")?;
            write!(patterns, " /P{index} 4 0 R")?;
        }
        let at = |offset: usize| page.saturating_add(offset);
        bodies.extend([
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents {} 0 R /Resources {} 0 R >>",
                at(1),
                at(2)
            )
            .into_bytes(),
            format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()).into_bytes(),
            format!(
                "<< /ColorSpace {} 0 R /ExtGState {} 0 R /XObject {} 0 R /Pattern {} 0 R >>",
                at(3),
                at(4),
                at(5),
                at(6)
            )
            .into_bytes(),
            format!("<<{spaces} >>").into_bytes(),
            format!("<<{states} >>").into_bytes(),
            format!("<<{forms} >>").into_bytes(),
            format!("<<{patterns} >>").into_bytes(),
        ]);
    }
    Ok(pdf::file("2.0", "\r\n", &bodies))
}

/// A file of one page whose resources name a `DefaultRGB` of a `CalRGB` space and a Separation space over `DeviceRGB`,
/// and list `count` axial shadings given directly in that space.
///
/// The space's tint is a sampled function of [`SHADING_TINT_SAMPLES`] RGB samples stored without a filter, and the page
/// fills in that space and paints each shading (ISO 32000-2:2020, 8.6.5.6, 8.6.6.4, 8.7.4.5.3).
///
/// # Errors
///
/// Never: writing to a `String` does not fail.
fn listed_shadings_file(count: usize) -> Made<Vec<u8>> {
    let (mut listed, mut content) = (
        String::new(),
        String::from("/CS0 cs 1 sc 0 0 10 10 re f q 0 20 50 50 re W n"),
    );
    for (index, end) in (0..count).zip((10_u8..60).cycle()) {
        write!(
            listed,
            " /Sh{index:04} << /ShadingType 2 /ColorSpace 6 0 R /Coords [0 0 {end} 0] /Function << /FunctionType 2 \
             /Domain [0 1] /C0 [0] /C1 [1] /N 1 >> >>"
        )?;
        write!(content, " /Sh{index:04} sh")?;
    }
    content.push_str(" Q");
    let data = vec![0x80; SHADING_TINT_SAMPLES.saturating_mul(3)];
    Ok(pdf::file("2.0", "\r\n", &[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R /Resources 5 0 R >>".to_vec(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()).into_bytes(),
        format!(
            "<< /ColorSpace << /DefaultRGB [/CalRGB << /WhitePoint [0.9505 1 1.089] >>] /CS0 6 0 R >> /Shading \
             <<{listed} >> >>"
        )
        .into_bytes(),
        b"[/Separation /Tint /DeviceRGB 7 0 R]".to_vec(),
        [
            format!(
                "<< /FunctionType 0 /Domain [0 1] /Range [0 1 0 1 0 1] /Size [{SHADING_TINT_SAMPLES}] /BitsPerSample 8 \
                 /Length {} >>\nstream\n",
                data.len()
            )
            .as_bytes(),
            &data,
            b"\nendstream",
        ]
        .concat(),
    ]))
}

/// A file of one page that sets by `Tf` a Type 3 font given directly under a name of [`LONG_NAME`] bytes before drawing
/// each of its [`TYPE3_FORMS`] forms.
///
/// Each, with empty resources of its own, shows the font's one glyph, which fills a square in the Separation space of
/// the font's [`padded_resources`], given directly (ISO 32000-2:2020, 7.8.3, 9.3.1, 9.6.4).
///
/// # Errors
///
/// Never: writing to a `String` does not fail.
fn long_font_name_file() -> Made<Vec<u8>> {
    let name = "F".repeat(LONG_NAME);
    let (mut names, mut content) = (String::new(), String::new());
    let mut forms = Vec::new();
    for (index, form) in (6_usize..).take(TYPE3_FORMS).enumerate() {
        write!(names, " /Fm{index} {form} 0 R")?;
        write!(content, "BT /{name} 10 Tf ET /Fm{index} Do ")?;
        let text = format!("BT {index} 0 Td (A) Tj ET");
        forms.push(
            format!(
                "<< /Type /XObject /Subtype /Form /BBox [0 0 100 100] /Resources << >> /Length {} >>\nstream\n\
                 {text}\nendstream",
                text.len()
            )
            .into_bytes(),
        );
    }
    let glyph = "10 0 d0 /CS0 cs 1 sc 0 0 10 10 re f";
    let mut bodies = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources << /Font << /{name} << /Type /Font \
             /Subtype /Type3 /FontBBox [0 0 10 10] /FontMatrix [0.1 0 0 0.1 0 0] /CharProcs << /a 4 0 R >> /Encoding \
             << /Type /Encoding /Differences [65 /a] >> /FirstChar 65 /LastChar 65 /Widths [10] /Resources {} >> >> \
             /XObject <<{names} >> >> /Contents 5 0 R >>",
            padded_resources()
        )
        .into_bytes(),
        format!("<< /Length {} >>\nstream\n{glyph}\nendstream", glyph.len()).into_bytes(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()).into_bytes(),
    ];
    bodies.extend(forms);
    Ok(pdf::file("2.0", "\r\n", &bodies))
}

/// Looks up each page of `file`, packed by [`packed`] where `pack`: the file's size, then the bytes the lookups
/// allocated and read.
///
/// # Errors
///
/// When packing, opening or a lookup fails.
fn lookups(file: Vec<u8>, pack: bool) -> Made<(u64, usize, u64)> {
    let bytes = if pack { packed(file)? } else { file };
    let size = u64::try_from(bytes.len())?;
    let read = Arc::new(AtomicU64::new(0));
    let read_at: Arc<dyn ReadAt> = Arc::new(Counting {
        bytes,
        read: Arc::clone(&read),
    });
    let document = Document::open(
        &Source::from_read_at(&read_at, &ReadAtSourceOptions::default())?,
        None,
        &OpenOptions::default(),
    )?;
    let pages = document.page_count()?;
    read.store(0, Ordering::Relaxed);
    let (found, allocated_bytes) = allocated(|| -> Result<(), PdfError> {
        for index in 0..pages {
            let mut at = PageOptions::default();
            at.index = index;
            drop(document.page(&at)?);
        }
        Ok(())
    });
    found?;
    Ok((size, allocated_bytes, read.load(Ordering::Relaxed)))
}

/// A file of one page drawing each of `forms` forms in `DeviceRGB`, then in a `CalRGB` space (ISO 32000-2:2020, 7.8.3,
/// 8.10.1).
///
/// # Errors
///
/// Never: writing to a `String` does not fail.
fn many_names_file(forms: usize) -> Made<Vec<u8>> {
    let (mut listed, mut content) = (String::new(), String::new());
    for (index, number) in (5_usize..).take(forms).enumerate() {
        write!(listed, "/F{index} {number} 0 R ")?;
        writeln!(content, "/DeviceRGB cs /F{index} Do /CS0 cs /F{index} Do")?;
    }
    let mut bodies = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 100 100] >>".to_vec(),
        named_page(&listed),
        format!(
            "<< /Length {} >>\nstream\n{content}\nendstream",
            content.len()
        )
        .into_bytes(),
    ];
    bodies.extend(iter::repeat_n(NAMED_FORM.to_vec(), forms));
    Ok(pdf::file("2.0", "\r\n", &bodies))
}

/// A file of one page whose catalog lists, by an array, `members` distinct strings of 40 digits, objects 5 on, in one
/// Flate object stream behind a cross-reference stream (ISO 32000-2:2020, 7.5.7, 7.5.8).
///
/// # Errors
///
/// Never in practice: on a number out of range.
fn members_file(members: usize) -> Made<Vec<u8>> {
    let container = members.saturating_add(5);
    let (mut offsets, mut texts, mut listed, mut packed_members) =
        (String::new(), String::new(), String::new(), Vec::new());
    for (index, number) in (0_u16..).zip(5..container) {
        write!(offsets, "{number} {} ", texts.len())?;
        writeln!(texts, "({index:040})")?;
        write!(listed, " {number} 0 R")?;
        packed_members.push((number, container, index));
    }
    let data = zlib(format!("{offsets}{texts}").as_bytes())?;
    let plain = vec![
        (
            1_u32,
            b"<< /Type /Catalog /Pages 2 0 R /List 4 0 R >>".to_vec(),
        ),
        (2, b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec()),
        (
            3,
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 10 10] >>".to_vec(),
        ),
        (4, format!("[{listed} ]").into_bytes()),
        (
            u32::try_from(container)?,
            [
                format!(
                    "<< /Type /ObjStm /N {members} /First {} /Filter /FlateDecode /Length {} >>\nstream\n",
                    offsets.len(),
                    data.len()
                )
                .as_bytes(),
                &data,
                b"\nendstream",
            ]
            .concat(),
        ),
    ];
    cross_referenced(plain, &packed_members, container.saturating_add(2))
}

/// A file of one page whose own resources name `count` `DeviceRGB` spaces and list `count` forms, each with resources
/// of its own, empty, filling a square in the colour space it is drawn in.
///
/// Its content selects each space by its name before drawing a form (ISO 32000-2:2020, 7.8.3, 8.6.8, 8.10.1).
///
/// # Errors
///
/// Never: writing to a `String` does not fail.
fn named_forms_file(count: usize) -> Made<Vec<u8>> {
    let (mut spaces, mut forms, mut content) = (String::new(), String::new(), String::new());
    for (index, number) in (0..count).zip(5_usize..) {
        write!(spaces, " /C{index:06} /DeviceRGB")?;
        write!(forms, " /F{index:06} {number} 0 R")?;
        writeln!(content, "/C{index:06} cs q /F{index:06} Do Q")?;
    }
    let fill = "0.5 0 0 sc 0 0 1 1 re f";
    let mut bodies = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 1 1] /Resources << /ColorSpace <<{spaces} >> /XObject \
             <<{forms} >> >> /Contents 4 0 R >>"
        )
        .into_bytes(),
        format!("<< /Length {} >>\nstream\n{content}endstream", content.len()).into_bytes(),
    ];
    bodies.extend(iter::repeat_n(
        format!(
            "<< /Type /XObject /Subtype /Form /BBox [0 0 1 1] /Resources << >> /Length {} >>\nstream\n{fill}\n\
             endstream",
            fill.len()
        )
        .into_bytes(),
        count,
    ));
    Ok(pdf::file("2.0", "\r\n", &bodies))
}

/// The resources of a page holding the `XObject` dictionary entries `listed`, and a `CalRGB` space `CS0` whose Y is its
/// green (ISO 32000-2:2020, 7.8.3, 8.6.5.3).
fn named_page(listed: &str) -> Vec<u8> {
    format!(
        "<< /Type /Page /Parent 2 0 R /Contents 4 0 R /Resources << /ColorSpace << /CS0 [/CalRGB << /WhitePoint \
         [0.9505 1 1.089] /Matrix [0 0 0 1 1 1 0 0 0] >>] >> /XObject << {listed}>> >> >>"
    )
    .into_bytes()
}

/// A file of one page whose resources name [`NEAR_STREAMS`] graphics state parameter dictionaries, each the one member
/// of its own Flate object stream.
///
/// Each stream is padded with spaces to 4 KiB short of [`NEAR_LIMIT`] bytes decoded, behind a cross-reference stream
/// (ISO 32000-2:2020, 7.5.7, 7.5.8, 8.4.5).
///
/// # Errors
///
/// Never in practice: on a number out of range.
fn near_limit_file() -> Made<Vec<u8>> {
    let length = usize::try_from(NEAR_LIMIT)?.saturating_sub(0x1000);
    let first = NEAR_STREAMS.saturating_add(4);
    let mut names = String::new();
    let mut streams = Vec::new();
    let mut packed = Vec::new();
    for (index, member) in (4_usize..).take(NEAR_STREAMS).enumerate() {
        let container = first.saturating_add(index);
        write!(names, " /G{index} {member} 0 R")?;
        let head = format!("{member} 0 ");
        let mut text = format!("{head}<< /Type /ExtGState /LW {index} >>").into_bytes();
        text.resize(length, b' ');
        let data = zlib(&text)?;
        streams.push((
            u32::try_from(container)?,
            [
                format!(
                    "<< /Type /ObjStm /N 1 /First {} /Filter /FlateDecode /Length {} >>\nstream\n",
                    head.len(),
                    data.len()
                )
                .as_bytes(),
                &data,
                b"\nendstream",
            ]
            .concat(),
        ));
        packed.push((member, container, 0_u16));
    }
    let mut plain = vec![
        (1_u32, b"<< /Type /Catalog /Pages 2 0 R >>".to_vec()),
        (2, b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec()),
        (
            3,
            format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 10 10] /Resources << /ExtGState <<{names} >> >> >>")
                .into_bytes(),
        ),
    ];
    plain.extend(streams);
    cross_referenced(
        plain,
        &packed,
        first.saturating_add(NEAR_STREAMS).saturating_add(1),
    )
}

/// A file of one page drawing a chain of [`NESTED_FORMS`] forms, each holding a string of [`NESTED_PAD`] bytes beside
/// the `Do` of the next, deflated, the last filling in colour (ISO 32000-2:2020, 7.8.2, 8.10.1).
///
/// # Errors
///
/// Never in practice: on a number out of range.
fn nested_operands_file() -> Made<Vec<u8>> {
    let deflated = |dictionary: &str, content: &[u8]| -> Made<Vec<u8>> {
        let data = zlib(content)?;
        Ok([
            format!(
                "<< {dictionary} /Filter /FlateDecode /Length {} >>\nstream\n",
                data.len()
            )
            .as_bytes(),
            &data,
            b"\nendstream",
        ]
        .concat())
    };
    let mut bodies = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources << /XObject << /F 5 0 R >> >> \
          /Contents 4 0 R >>"
            .to_vec(),
        deflated("", b"/F Do")?,
    ];
    let mut padded = b"(".to_vec();
    padded.resize(NESTED_PAD.saturating_add(1), b'a');
    padded.extend_from_slice(b") /F Do");
    for number in (5_usize..).take(NESTED_FORMS) {
        let next = number.saturating_add(1);
        let form = "/Type /XObject /Subtype /Form /BBox [0 0 100 100]";
        bodies.push(if next < NESTED_FORMS.saturating_add(5) {
            deflated(
                &format!("{form} /Resources << /XObject << /F {next} 0 R >> >>"),
                &padded,
            )?
        } else {
            deflated(form, b"0 0 1 rg 0 0 100 100 re f")?
        });
    }
    Ok(pdf::file("2.0", "\r\n", &bodies))
}

/// A file of one page whose resources list an axial shading given directly in a Separation space, then a `DefaultRGB`
/// of a `CalRGB` space, then a 1 x 1 image in another Separation space.
///
/// Each Separation space is over `DeviceRGB` with a [`sampled_tint`] of its own, and the page paints the shading in
/// half of it and the image in the other (ISO 32000-2:2020, 7.8.3, 8.6.5.6, 8.6.6.4, 8.7.4.5.3, 8.9.5).
///
/// # Errors
///
/// Never in practice: on a number out of range.
fn nested_tints_file() -> Made<Vec<u8>> {
    let content = "q 0 0 50 50 re W n /Sh sh Q q 50 0 0 50 50 0 cm /Im Do Q";
    Ok(pdf::file("2.0", "\r\n", &[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R /Resources 5 0 R >>".to_vec(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()).into_bytes(),
        format!(
            "<< /Shading << /Sh {} >> /ColorSpace << /DefaultRGB [/CalRGB << /WhitePoint [0.9505 1 1.089] >>] >> \
             /XObject << /Im 10 0 R >> >>",
            axial(8)
        )
        .into_bytes(),
        b"[/Separation /A /DeviceRGB 7 0 R]".to_vec(),
        sampled_tint(0x80)?,
        b"[/Separation /B /DeviceRGB 9 0 R]".to_vec(),
        sampled_tint(0x40)?,
        b"<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace 6 0 R /BitsPerComponent 8 /Length 1 >>\nstream\n\
          \x80\nendstream"
            .to_vec(),
    ]))
}

/// [`linked_page`] with its annotations from 10 on, behind two unfiltered cross-reference streams.
///
/// The newest of [`XREF_SIZE`] free objects from 10 + [`MIDDLE`], the one before of every object below
/// (ISO 32000-2:2020, 7.5.8).
///
/// # Errors
///
/// If an offset passes `u32::MAX`.
fn newer_long_xref_file() -> Made<Vec<u8>> {
    let first = MIDDLE.saturating_add(10);
    let size = first.saturating_add(XREF_SIZE);
    let (mut file, used) = linked_page(10)?;
    let older = xref_section(&mut file, (4, 0, first, size), &used, None)?;
    let newest = xref_section(&mut file, (5, first, XREF_SIZE, size), &used, Some(older))?;
    file.extend_from_slice(format!("startxref\n{newest}\n%%EOF\n").as_bytes());
    Ok(file)
}

/// A file of one page showing a glyph of a TrueType font whose program, with a table of noise Flate can't shorten,
/// decodes to under half [`FONT_LIMIT`] bytes by less than 16 KiB.
///
/// The program and its subset fit the limit (ISO 32000-2:2020, 9.6.3, 9.9; RFC 1951).
///
/// # Errors
///
/// Never in practice: on a number out of range.
fn noise_font_file() -> Made<Vec<u8>> {
    let half = usize::try_from(FONT_LIMIT)?
        .checked_div(2)
        .ok_or("a size")?;
    let mut state = 0x2545_F491_u32;
    // Xorshift (G. Marsaglia, 2003), its highest byte.
    let noise = iter::repeat_with(|| {
        state ^= state.wrapping_shl(13);
        state ^= state.wrapping_shr(17);
        state ^= state.wrapping_shl(5);
        u8::try_from(state.wrapping_shr(24)).unwrap_or_default()
    })
    .take(half.saturating_sub(0x4000))
    .collect();
    table_font_file(noise)
}

/// Saving [`members_file`] of [`STREAM_MEMBERS`] members reads at most four times the bytes saving one of a quarter as
/// many reads, and that file once more.
///
/// Neither its object stream nor its cross-reference stream is read again for each member (ISO 32000-2:2020, 7.5.7,
/// 7.5.8).
///
/// # Panics
///
/// If a file cannot be made or saved, or the larger reads past the bound.
#[test]
fn object_stream_members_reads_are_bounded() {
    let found = scaled_reads(members_file, STREAM_MEMBERS, None, &SaveOptions::default())
        .map_err(|error| error.to_string());
    assert!(
        matches!(found, Ok((most, (read, _, _))) if read <= most),
        "the most bytes to read, then bytes read, the most between reports and the reports {found:?}"
    );
}

/// Putting the [`LINKS`] functions of [`chain_file`], each referring to the next, in object streams holds no more than
/// [`OBJECT_STREAMS_BOUND`] beyond what a plain save holds (ISO 32000-2:2020, 7.5.7, 7.5.8).
#[test]
fn object_streams_chain_is_bounded() {
    beyond_plain_within(
        Ok(chain_file(LINKS)),
        &optimized(Optimization::ObjectStreams),
        OBJECT_STREAMS_BOUND,
    );
}

/// A file of one page that fills, then holds a comment of [`OPERANDS`] bytes and an `RG` of [`OPERANDS`] empty names
/// before its own three operands, deflated (ISO 32000-2:2020, 7.2.4, 7.3.5, 7.8.2).
///
/// # Errors
///
/// Never in practice: on a number out of range.
fn operands_file() -> Made<Vec<u8>> {
    let mut content = b"0 0 1 rg 0 0 50 50 re f\n%".to_vec();
    content.resize(content.len().saturating_add(OPERANDS), b'%');
    content.push(b'\n');
    content.resize(content.len().saturating_add(OPERANDS), b'/');
    content.extend_from_slice(b" 0 0 1 RG 0 0 m 100 100 l S");
    let data = zlib(&content)?;
    Ok(pdf::file(
        "2.0",
        "\r\n",
        &[
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R >>".to_vec(),
            [
                format!(
                    "<< /Length {} /Filter /FlateDecode >>\nstream\n",
                    data.len()
                )
                .as_bytes(),
                &data,
                b"\nendstream",
            ]
            .concat(),
        ],
    ))
}

/// The PDF files of `tests/corpus/optimize/` whose names before the extension `keep` accepts, sorted, and their bytes.
///
/// # Panics
///
/// If the folder cannot be listed, holds no PDF file `keep` accepts, or a file cannot be read.
fn optimize_corpus(keep: fn(&str) -> bool) -> Vec<(String, Vec<u8>)> {
    let folder = format!("{}/../corpus/optimize", env!("CARGO_MANIFEST_DIR"));
    let listed = fs::read_dir(&folder).and_then(Iterator::collect::<io::Result<Vec<_>>>);
    assert!(listed.is_ok(), "{folder}: {listed:?}");
    let mut names: Vec<String> = listed
        .unwrap_or_default()
        .iter()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| {
            let path = Path::new(name);
            path.extension().is_some_and(|extension| extension == "pdf")
                && path
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .is_some_and(keep)
        })
        .collect();
    names.sort_unstable();
    assert!(!names.is_empty(), "{folder}: no file");
    names
        .into_iter()
        .map(|name| {
            let read = fs::read(format!("{folder}/{name}"));
            assert!(read.is_ok(), "{name}: read {read:?}");
            (name, read.unwrap_or_default())
        })
        .collect()
}

/// Save options applying `optimization`.
fn optimized(optimization: Optimization) -> SaveOptions {
    let mut options = SaveOptions::default();
    options.optimizations = vec![optimization];
    options
}

/// A file of [`ORDERED_PAGES`] pages, each filling a square in RGB by its own content stream, whose page tree node and
/// pages are members of one Flate object stream in that order.
///
/// Each member is [`ORDERED_SPACING`] bytes after the one before past a comment, behind a cross-reference stream: the
/// stream decodes to just under [`ORDERED_LIMIT`] (ISO 32000-2:2020, 7.2.4, 7.5.7, 7.5.8).
///
/// # Errors
///
/// If the object stream decodes to [`ORDERED_LIMIT`] bytes or more, or on a number out of range.
fn ordered_pages_file() -> Made<Vec<u8>> {
    let contents = ORDERED_PAGES.saturating_add(3);
    let container = contents.saturating_add(ORDERED_PAGES);
    let mut kids = String::new();
    let mut members = Vec::new();
    let mut plain = vec![(1_u32, b"<< /Type /Catalog /Pages 2 0 R >>".to_vec())];
    for (index, (page, content)) in (3..contents).zip(contents..).enumerate() {
        write!(kids, " {page} 0 R")?;
        members.push((
            page,
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents {content} 0 R >>"
            ),
        ));
        let text = format!("1 0 0 rg {index} 0 1 1 re f");
        plain.push((
            u32::try_from(content)?,
            format!("<< /Length {} >>\nstream\n{text}\nendstream", text.len()).into_bytes(),
        ));
    }
    members.insert(
        0,
        (
            2,
            format!("<< /Type /Pages /Kids [{kids} ] /Count {ORDERED_PAGES} >>"),
        ),
    );
    let (mut offsets, mut texts, mut packed) = (String::new(), String::new(), Vec::new());
    for (index, &(number, ref member)) in (0_u16..).zip(&members) {
        let gap = usize::from(index)
            .saturating_mul(ORDERED_SPACING)
            .saturating_sub(texts.len());
        if gap > 1 {
            // A comment of letters, no two alike in turn, which the zlib stream keeps as literals.
            texts.push('%');
            texts.extend(('a'..='z').cycle().take(gap.saturating_sub(2)));
            texts.push('\n');
        }
        write!(offsets, "{number} {} ", texts.len())?;
        writeln!(texts, "{member}")?;
        packed.push((number, container, index));
    }
    let text = format!("{offsets}{texts}");
    if u64::try_from(text.len())? >= ORDERED_LIMIT {
        return Err("an object stream past the limit".into());
    }
    let data = zlib(text.as_bytes())?;
    plain.push((
        u32::try_from(container)?,
        [
            format!(
                "<< /Type /ObjStm /N {} /First {} /Filter /FlateDecode /Length {} >>\nstream\n",
                members.len(),
                offsets.len(),
                data.len()
            )
            .as_bytes(),
            &data,
            b"\nendstream",
        ]
        .concat(),
    ));
    cross_referenced(plain, &packed, container.saturating_add(2))
}

/// A file of one page showing in a CFF font the odd codes 33 to 125, by the standard encoding and the `ISOAdobe`
/// charset the even glyphs 2 to 94.
///
/// Its charstrings index of [`GLYPHS`] entries gives each even glyph all [`REGION`] bytes of its data, an endchar then
/// zeros, and each odd one the span back to their start, deflated (ISO 32000-2:2020, 9.9; TN 5176, 5, 12, 13).
///
/// # Errors
///
/// Never in practice: on a number out of range.
fn overlap_file() -> Made<Vec<u8>> {
    // After the header, the name index of F, the top dict index and empty string and global subroutine indexes.
    let charstrings = 36_usize;
    let offsets = usize::from(GLYPHS).saturating_add(1);
    let private = charstrings
        .saturating_add(3)
        .saturating_add(offsets.saturating_mul(4))
        .saturating_add(REGION);
    // CharStrings (17) and an empty Private (18) dict after them (TN 5176, 9).
    let top = [
        integer(charstrings)?,
        vec![17],
        integer(0)?,
        integer(private)?,
        vec![18],
    ]
    .concat();
    let mut program = vec![1, 0, 4, 1, 0, 1, 1, 1, 2, b'F', 0, 1, 1, 1];
    program.push(u8::try_from(top.len().saturating_add(1))?);
    program.extend(top);
    program.extend([0, 0, 0, 0, 0, GLYPHS, 4]);
    for index in 0..offsets {
        let offset = if index & 1 == 0 {
            1
        } else {
            REGION.saturating_add(1)
        };
        program.extend(integer(offset)?.get(1..).ok_or("an offset")?);
    }
    program.push(0x0E);
    program.resize(private, 0);
    let mut text = String::new();
    for code in (33_u8..=125).step_by(2) {
        if matches!(code, b'(' | b')' | b'\\') {
            text.push('\\');
        }
        text.push(char::from(code));
    }
    Ok(cff_file("Overlap", (33, 125), &text, &zlib(&program)?))
}

/// A file of one page whose resources name a `DefaultRGB` of a `CalRGB` space and a `Shading` dictionary of `count`
/// axial shadings in `DeviceRGB`, by reference or, with `direct`, given directly.
///
/// Each shading is of an exponential function of its own, and the page paints them one after another (ISO 32000-2:2020,
/// 7.10.3, 8.6.5.6, 8.7.4.5.3).
///
/// # Errors
///
/// If `count` is over 65,536.
fn own_functions_file(count: usize, direct: bool) -> Made<Vec<u8>> {
    let mut listed = String::new();
    let mut content = String::from("0 0 1 1 re W n");
    let mut shadings = Vec::new();
    for index in 0..count {
        let wide = u16::try_from(index)?;
        let shading = format!(
            "<</ShadingType 2/ColorSpace/DeviceRGB/Coords[0 0 1 0]/Function<</FunctionType 2/Domain[0 1]/C0[1 0 0]\
             /C1[0.{:05} 0.{:05} 0.5]/N 1>>>>",
            wide.wrapping_mul(0x9E37),
            wide.wrapping_mul(0x61C9)
        );
        if direct {
            write!(listed, "/S{index}{shading}")?;
        } else {
            write!(listed, "/S{index} {} 0 R", index.saturating_add(6))?;
            shadings.push(shading.into_bytes());
        }
        write!(content, " /S{index} sh")?;
    }
    let mut bodies = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 1 1] /Contents 4 0 R /Resources << /ColorSpace << /DefaultRGB \
          [/CalRGB << /WhitePoint [0.9505 1 1.089] /Gamma [2.2 2.2 2.2] >>] >> /Shading 5 0 R >> >>"
            .to_vec(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()).into_bytes(),
        format!("<<{listed}>>").into_bytes(),
    ];
    bodies.extend(shadings);
    Ok(pdf::file("2.0", "\r\n", &bodies))
}

/// Asserts that turning grey [`own_functions_file`] of `count` shadings, with `direct` given directly, under a decoded
/// limit of `limit` succeeds.
///
/// Its page renders at that limit, and turning grey holds no more than `bound` beyond what a plain save holds.
///
/// # Panics
///
/// If the file cannot be made, its page does not render under `limit`, or as [`limited_within`].
fn own_functions_within(count: usize, direct: bool, limit: u64, bound: usize) {
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    let file = own_functions_file(count, direct).map_err(|error| error.to_string());
    let drawn = file.clone().map(|bytes| rendered(bytes, limit));
    assert_eq!(drawn, Ok(Ok(())), "render");
    limited_within(file.map_err(Into::into), limit, &options, bound, Ok(()));
}

/// A file of one page whose own resources list `count` images of one RGB pixel, or axial shadings in RGB where
/// `shaded`, beside a `DefaultRGB` of a `CalRGB` space.
///
/// Its content draws each once (ISO 32000-2:2020, 8.6.5.6, 8.7.4.5.3, 8.9.5).
///
/// # Errors
///
/// Never: each sample is masked to fit a byte, and writing to a `String` does not fail.
fn own_images_file(count: usize, shaded: bool) -> Made<Vec<u8>> {
    let (mut listed, mut content, mut parts) = (String::new(), String::new(), Vec::new());
    for (index, number) in (0..count).zip(5_usize..) {
        write!(listed, " /P{index:06} {number} 0 R")?;
        if shaded {
            writeln!(content, "q 0 0 1 1 re W n /P{index:06} sh Q")?;
            parts.push(
                format!(
                    "<< /ShadingType 2 /ColorSpace /DeviceRGB /Coords [0 0 1 0] /Function << /FunctionType 2 /Domain \
                     [0 1] /C0 [{} 0 0] /C1 [0 0 1] /N 1 >> >>",
                    index & 1
                )
                .into_bytes(),
            );
        } else {
            writeln!(content, "q /P{index:06} Do Q")?;
            let sample = |factor: usize| u8::try_from(index.wrapping_mul(factor) & 0xFF);
            let mut image =
                b"<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceRGB \
                /BitsPerComponent 8 /Length 3 >>\nstream\n"
                    .to_vec();
            image.extend_from_slice(&[sample(7)?, sample(13)?, sample(29)?]);
            image.extend_from_slice(b"\nendstream");
            parts.push(image);
        }
    }
    let category = if shaded { "Shading" } else { "XObject" };
    let mut bodies = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 1 1] /Resources << /ColorSpace << /DefaultRGB [/CalRGB << \
             /WhitePoint [0.9505 1 1.089] >>] >> /{category} <<{listed} >> >> /Contents 4 0 R >>"
        )
        .into_bytes(),
        format!("<< /Length {} >>\nstream\n{content}endstream", content.len()).into_bytes(),
    ];
    bodies.extend(parts);
    Ok(pdf::file("2.0", "\r\n", &bodies))
}

/// `file` saved with its streams compressed and its objects in object streams.
///
/// # Errors
///
/// When opening, saving or taking the output fails.
fn packed(file: Vec<u8>) -> Made<Vec<u8>> {
    let mut options = SaveOptions::default();
    options.optimizations = vec![Optimization::CompressStreams, Optimization::ObjectStreams];
    let mut source = BytesSourceOptions::default();
    source.bytes = Arc::new(file);
    let sink = kept()?;
    drop(
        Document::open(&Source::from_bytes(&source)?, None, &OpenOptions::default())?
            .save(&sink, None, &options)?,
    );
    Ok(sink.take_bytes()?)
}

/// A file of one page whose resources name `members`, graphics state parameter dictionaries, objects 5 on, in one Flate
/// object stream, object 4.
///
/// It is behind a cross-reference stream (ISO 32000-2:2020, 7.5.7, 7.5.8, 8.4.5).
///
/// # Errors
///
/// On a number out of range, as past 65,536 `members`.
fn packed_states(members: &[String]) -> Made<Vec<u8>> {
    let mut offsets = String::new();
    let mut texts = String::new();
    let mut names = String::new();
    let mut packed = Vec::new();
    for (index, (number, member)) in (5_usize..).zip(members).enumerate() {
        write!(offsets, "{number} {} ", texts.len())?;
        writeln!(texts, "{member}")?;
        write!(names, " /G{index} {number} 0 R")?;
        packed.push((number, 4, u16::try_from(index)?));
    }
    let data = zlib(format!("{offsets}{texts}").as_bytes())?;
    let container = [
        format!(
            "<< /Type /ObjStm /N {} /First {} /Filter /FlateDecode /Length {} >>\nstream\n",
            members.len(),
            offsets.len(),
            data.len()
        )
        .as_bytes(),
        &data,
        b"\nendstream",
    ]
    .concat();
    cross_referenced(
        vec![
            (1, b"<< /Type /Catalog /Pages 2 0 R >>".to_vec()),
            (2, b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec()),
            (
                3,
                format!(
                    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 10 10] /Resources << /ExtGState <<{names} >> >> >>"
                )
                .into_bytes(),
            ),
            (4, container),
        ],
        &packed,
        members.len().saturating_add(6),
    )
}

/// A file of one page showing a glyph of a TrueType font whose program, with a table of zeros, decodes to under
/// [`FONT_LIMIT`] bytes by less than 4 KiB (ISO 32000-2:2020, 9.6.3, 9.9).
///
/// # Errors
///
/// Never in practice: on a number out of range.
fn padded_font_file() -> Made<Vec<u8>> {
    table_font_file(vec![0; usize::try_from(FONT_LIMIT)?.saturating_sub(0x1000)])
}

/// A file of one page that fills in RGB, draws a 64 x 64 RGB image 16 pt a side and shows a glyph of a TrueType font.
///
/// Its resources, font and font descriptor are the first members of a Flate object stream that spaces after them make
/// decode to 4 KiB short of [`PADDED_LIMIT`] bytes, behind a cross-reference stream (ISO 32000-2:2020, 7.5.7, 7.5.8,
/// 8.9.5, 9.6.3).
///
/// # Errors
///
/// Never in practice: on a number out of range.
fn padded_members_file() -> Made<Vec<u8>> {
    let content =
        "1 0 0 rg 0 0 50 50 re f q 16 0 0 16 60 60 cm /Im0 Do Q BT /F1 10 Tf 10 10 Td (A) Tj ET";
    let [font, descriptor] = truetype_objects(7, 8);
    let members = [
        (
            5,
            "<< /Font << /F1 6 0 R >> /XObject << /Im0 9 0 R >> >>".to_owned(),
        ),
        (6, String::from_utf8(font)?),
        (7, String::from_utf8(descriptor)?),
    ];
    let decoded = usize::try_from(PADDED_LIMIT)?.saturating_sub(0x1000);
    cross_referenced(
        vec![
            (1, b"<< /Type /Catalog /Pages 2 0 R >>".to_vec()),
            (2, b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec()),
            (
                3,
                b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources 5 0 R /Contents 4 0 R >>".to_vec(),
            ),
            (
                4,
                format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()).into_bytes(),
            ),
            (8, program_stream(&truetype(Vec::new())?)?),
            (
                9,
                [
                    b"<< /Type /XObject /Subtype /Image /Width 64 /Height 64 /ColorSpace /DeviceRGB /BitsPerComponent 8 \
                      /Length 12288 >>\nstream\n"
                        .as_slice(),
                    &[0x80; 0x3000],
                    b"\nendstream",
                ]
                .concat(),
            ),
            (10, padded_stream(&members, decoded, b" ")?),
        ],
        &[(5, 10, 0), (6, 10, 1), (7, 10, 2)],
        12,
    )
}

/// Resources of a Type 3 font: a Separation space, red at tint 1, and a property list of a string of [`TYPE3_PAD`]
/// bytes (ISO 32000-2:2020, 8.6.6.4, 9.6.4, 14.6.2).
fn padded_resources() -> String {
    format!(
        "<< /ColorSpace << /CS0 [/Separation /Red /DeviceRGB << /FunctionType 2 /Domain [0 1] /C0 [1 1 1] /C1 [1 0 0] \
         /N 1 >>] >> /Properties << /P0 << /Pad ({}) >> >> >>",
        "a".repeat(TYPE3_PAD)
    )
}

/// A Flate object stream of `members`, by number, first, then `pad` repeated up to `decoded` bytes decoded
/// (ISO 32000-2:2020, 7.5.7).
///
/// # Errors
///
/// Never in practice: on a number out of range.
fn padded_stream(members: &[(usize, String)], decoded: usize, pad: &[u8]) -> Made<Vec<u8>> {
    let (mut offsets, mut texts) = (String::new(), String::new());
    for member in members {
        write!(offsets, "{} {} ", member.0, texts.len())?;
        writeln!(texts, "{}", member.1)?;
    }
    let mut text = format!("{offsets}{texts}").into_bytes();
    let rest = decoded.saturating_sub(text.len());
    text.extend(pad.iter().cycle().take(rest));
    let data = zlib(&text)?;
    Ok([
        format!(
            "<< /Type /ObjStm /N {} /First {} /Filter /FlateDecode /Length {} >>\nstream\n",
            members.len(),
            offsets.len(),
            data.len()
        )
        .as_bytes(),
        &data,
        b"\nendstream",
    ]
    .concat())
}

/// Looking up each page of [`flat_tree_file`] of [`LOOKUP_PAGES`] pages allocates at most four times what those of one
/// of a quarter as many pages do, and [`LOOKUP_SLACK`] more.
///
/// It also reads at most four times their bytes, and the file once more, both as it is and saved with its objects in
/// object streams: a lookup does not read every earlier kid again, nor decode an object stream again for each member
/// (ISO 32000-2:2020, 7.5.7, 7.7.3.2).
///
/// # Panics
///
/// If a file cannot be made or looked up, or the larger allocates or reads past its bound.
#[test]
fn page_lookups_are_bounded() {
    for pack in [false, true] {
        let found = [
            LOOKUP_PAGES.checked_div(4).unwrap_or_default(),
            LOOKUP_PAGES,
        ]
        .map(|pages| {
            flat_tree_file(pages)
                .and_then(|file| lookups(file, pack))
                .map_err(|error| error.to_string())
        });
        assert!(
            matches!(
                &found,
                [Ok((_, few, few_read)), Ok((size, many, many_read))]
                    if *many <= few.saturating_mul(4).saturating_add(LOOKUP_SLACK)
                        && *many_read <= few_read.saturating_mul(4).saturating_add(*size)
            ),
            "packed {pack}: size, bytes allocated and read looking up the pages of a quarter as many, then of all \
             {found:?}"
        );
    }
}

/// Looking up each page of [`sectioned_file`] of [`SECTION_ENTRIES`] entries allocates at most [`LOOKUP_SLACK`] more
/// and reads at most the file once more than of one of a tenth as many.
///
/// A lookup does not decode the cross-reference stream again (ISO 32000-2:2020, 7.5.8, 7.7.3.2).
///
/// # Panics
///
/// If a file cannot be made or looked up, or the larger allocates or reads past its bound.
#[test]
fn page_lookups_behind_long_xref_streams_are_bounded() {
    let found = [
        SECTION_ENTRIES.checked_div(10).unwrap_or_default(),
        SECTION_ENTRIES,
    ]
    .map(|size| {
        sectioned_file(size)
            .and_then(|file| lookups(file, false))
            .map_err(|error| error.to_string())
    });
    assert!(
        matches!(
            &found,
            [Ok((_, few, few_read)), Ok((size, many, many_read))]
                if *many <= few.saturating_add(LOOKUP_SLACK) && *many_read <= few_read.saturating_add(*size)
        ),
        "size, bytes allocated and read looking up the pages behind a tenth as many entries, then all {found:?}"
    );
}

/// Looking up every page of [`sectioned_file`] of [`LOOKUPS_HELD_ENTRIES`] entries, and of [`held_streams_file`],
/// leaves the document holding no more than [`LOOKUPS_HELD_BOUND`].
///
/// Of [`held_streams_file`] under [`LOOKUPS_LIMIT`] it holds no more than [`LOOKUPS_LIMITED_BOUND`]: what it keeps for
/// later operations is bounded by work and the limit, not by the cross-reference stream or the object streams read
/// (ISO 32000-2:2020, 7.5.7, 7.5.8).
///
/// # Panics
///
/// If a file cannot be made or looked up, or the document keeps more than its bound.
#[test]
fn page_lookups_keep_little() {
    let found = [
        (
            sectioned_file(LOOKUPS_HELD_ENTRIES),
            None,
            LOOKUPS_HELD_BOUND,
        ),
        (held_streams_file(), None, LOOKUPS_HELD_BOUND),
        (
            held_streams_file(),
            Some(LOOKUPS_LIMIT),
            LOOKUPS_LIMITED_BOUND,
        ),
    ]
    .map(|(made, limit, bound)| {
        let held = || -> Made<usize> {
            let mut source = BytesSourceOptions::default();
            source.bytes = Arc::new(made?);
            let policy = limit.map(policy).transpose()?;
            let document = Document::open(
                &Source::from_bytes(&source)?,
                policy.as_ref(),
                &OpenOptions::default(),
            )?;
            let pages = document.page_count()?;
            let (looked, bytes) = retained(|| -> Result<(), PdfError> {
                for index in 0..pages {
                    let mut at = PageOptions::default();
                    at.index = index;
                    drop(document.page(&at)?);
                }
                Ok(())
            });
            looked?;
            Ok(bytes)
        };
        held()
            .map(|bytes| (bytes, bound))
            .map_err(|error| error.to_string())
    });
    assert!(
        found
            .iter()
            .all(|held| held.as_ref().is_ok_and(|&(bytes, bound)| bytes <= bound)),
        "bytes held and bound after looking up the pages behind a long cross-reference stream, then in object streams, \
         then those under a limit {found:?}"
    );
}

/// A file of [`MEMBER_PAGES`] pages, each filling in the Separation space its own resources name by one content stream
/// they share.
///
/// Its pages, then their resources, are members of one Flate object stream, each followed by `pad` pairs of a space and
/// a line feed, behind a cross-reference stream (ISO 32000-2:2020, 7.5.7, 7.5.8, 8.6.6.4).
///
/// # Errors
///
/// Never in practice: on a number out of range.
fn page_members_file(pad: usize) -> Made<Vec<u8>> {
    let content = "/CS0 cs 0.5 scn 10 10 80 80 re f";
    let resources = MEMBER_PAGES.saturating_add(5);
    let mut kids = String::new();
    let mut members = Vec::new();
    for (page, own) in (5..resources).zip(resources..) {
        write!(kids, " {page} 0 R")?;
        members.push((
            page,
            format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources {own} 0 R /Contents 4 0 R >>"),
        ));
    }
    for (index, own) in (resources..).take(MEMBER_PAGES).enumerate() {
        members.push((
            own,
            format!(
                "<< /ColorSpace << /CS0 [/Separation /S{index} /DeviceRGB << /FunctionType 2 /Domain [0 1] /C0 [1 1 1] \
                 /C1 [1 0 0] /N 1 >>] >> >>"
            ),
        ));
    }
    let count = members.len();
    let (mut offsets, mut texts, mut packed) = (String::new(), String::new(), Vec::new());
    for (index, (number, member)) in (0_u16..).zip(members) {
        write!(offsets, "{number} {} ", texts.len())?;
        write!(texts, "{member}{}", " \n".repeat(pad))?;
        packed.push((number, 3, index));
    }
    let data = zlib(format!("{offsets}{texts}").as_bytes())?;
    // The content stream last, before the cross-reference stream.
    cross_referenced(
        vec![
            (1_u32, b"<< /Type /Catalog /Pages 2 0 R >>".to_vec()),
            (
                2,
                format!("<< /Type /Pages /Kids [{kids} ] /Count {MEMBER_PAGES} >>").into_bytes(),
            ),
            (
                3,
                [
                    format!(
                        "<< /Type /ObjStm /N {count} /First {} /Filter /FlateDecode /Length {} >>\nstream\n",
                        offsets.len(),
                        data.len()
                    )
                    .as_bytes(),
                    &data,
                    b"\nendstream",
                ]
                .concat(),
            ),
            (
                4,
                format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()).into_bytes(),
            ),
        ],
        &packed,
        resources.saturating_add(MEMBER_PAGES).saturating_add(1),
    )
}

/// Asserts that saving [`page_members_file`] with `options`, its object stream decoding to under and past 1 MiB, reads
/// no more than a plain save does and twice the file.
///
/// Once more to walk the content and once to change it.
///
/// # Panics
///
/// If a file cannot be made or saved, or the optimized save reads more than a plain one and twice the file.
fn page_members_reads_within(options: &SaveOptions) {
    let found = [MEMBER_PAD_UNDER, MEMBER_PAD].map(|pad| {
        page_members_file(pad)
            .and_then(|file| {
                Ok((
                    u64::try_from(file.len())?,
                    save_reads(&file, None, &SaveOptions::default())?,
                    save_reads(&file, None, options)?,
                ))
            })
            .map_err(|error| error.to_string())
    });
    assert!(
        found.iter().all(|reads| matches!(
            *reads,
            Ok((length, plain, optimized))
                if (1..=plain.saturating_add(length.saturating_mul(2))).contains(&optimized)
        )),
        "length, bytes read plain and optimized {found:?}"
    );
}

/// The pages of `file`, opened under [`CORPUS_LIMIT`]; 1 where it cannot tell.
fn pages(file: &[u8]) -> u64 {
    let mut source = BytesSourceOptions::default();
    source.bytes = Arc::new(file.to_vec());
    let counted = || -> Result<u32, PdfError> {
        Document::open(
            &Source::from_bytes(&source)?,
            Some(&policy(CORPUS_LIMIT)?),
            &OpenOptions::default(),
        )?
        .page_count()
    };
    counted().map_or(1, u64::from)
}

/// Asserts that saving with `options` the part of a page split from [`annotated_file`] reads at most twice the bytes a
/// plain save of it reads.
///
/// Each object stream is decoded once, not again for each member read.
///
/// # Panics
///
/// If the file cannot be made or saved, or the optimized save reads more than twice the bytes of the plain one.
fn part_reads_within(options: &SaveOptions) {
    let found = annotated_file()
        .and_then(|file| {
            Ok((
                reads_of(&file, None, &SaveOptions::default(), first_part, None)?,
                reads_of(&file, None, options, first_part, None)?,
            ))
        })
        .map_err(|error| error.to_string());
    assert!(
        matches!(found, Ok((plain, optimized)) if (1..=plain.saturating_mul(2)).contains(&optimized)),
        "bytes read plain and optimized {found:?}"
    );
}

/// A file of one page whose catalog lists the first member of each of four object streams, then each second member, by a
/// cross-reference stream (ISO 32000-2:2020, 7.5.7, 7.5.8).
///
/// # Errors
///
/// Never in practice: on a number out of range.
fn predicted_file() -> Made<Vec<u8>> {
    let members = [100_u32, 102, 104, 106];
    let listed = members
        .iter()
        .chain(&members)
        .zip((0_u8..8).map(|place| u32::from(place >= 4)))
        .map(|(first, second)| format!("{} 0 R", first.saturating_add(second)))
        .collect::<Vec<_>>()
        .join(" ");
    let mut plain = vec![
        (
            1_u32,
            format!("<< /Type /Catalog /Pages 2 0 R /Arr [{listed}] >>").into_bytes(),
        ),
        (2, b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec()),
        (
            3,
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 10 10] >>".to_vec(),
        ),
    ];
    for (number, first) in (10_u32..).zip(members) {
        plain.push((number, container(first)?));
    }
    let mut packed = Vec::new();
    for (container, first) in (10_usize..).zip(members) {
        for index in 0..2_u16 {
            let number = usize::try_from(first)?.saturating_add(usize::from(index));
            packed.push((number, container, index));
        }
    }
    cross_referenced(plain, &packed, 108)
}

/// A file of one page showing in a CFF font the code 33, by the standard encoding and the `ISOAdobe` charset glyph 2 of
/// 4.
///
/// Its Top DICT names a Private DICT of [`ZEROS`] zeros, then an empty one (ISO 32000-2:2020, 9.9; TN 5176, 4, 9, 15).
///
/// # Errors
///
/// Never in practice: on a number out of range.
fn privates_file() -> Made<Vec<u8>> {
    // Glyphs 0 and 1 empty, 2 and 3 a line each (TN 5177, 4.1).
    let line = [139_u8, 139, 21, 239, 139, 5, 14];
    let mut index = vec![0, 4, 1, 1, 2, 3];
    let mut data = vec![14, 14];
    for _ in 0..2_u8 {
        data.extend(line);
        index.push(u8::try_from(data.len().saturating_add(1))?);
    }
    index.extend(data);
    // After the header, the name index of F, the top dict index and empty string and global subroutine indexes.
    let charstrings = 47_usize;
    let private = charstrings.saturating_add(index.len());
    // CharStrings (17), then the zeros after them and an empty dict as Private (18) (TN 5176, 9).
    let top = [
        integer(charstrings)?,
        vec![17],
        integer(ZEROS)?,
        integer(private)?,
        vec![18],
        integer(0)?,
        integer(0)?,
        vec![18],
    ]
    .concat();
    let mut program = vec![1, 0, 4, 1, 0, 1, 1, 1, 2, b'F', 0, 1, 1, 1];
    program.push(u8::try_from(top.len().saturating_add(1))?);
    program.extend(top);
    program.extend([0, 0, 0, 0]);
    program.extend(index);
    program.resize(private.saturating_add(ZEROS), 0);
    Ok(cff_file("Privates", (33, 33), "!", &zlib(&program)?))
}

/// A calculator function of the sine of `36000 + index` times its input, in degrees: at least 100 periods, in
/// `DeviceRGB` grey (ISO 32000-2:2020, 7.10.5).
fn program(index: usize) -> Vec<u8> {
    let text = format!(
        "{{{} mul sin 1 add 2 div dup dup}}",
        36_000_usize.saturating_add(index)
    );
    format!(
        "<< /FunctionType 4 /Domain [0 1] /Range [0 1 0 1 0 1] /Length {} >>\nstream\n{text}\nendstream",
        text.len()
    )
    .into_bytes()
}

/// The Flate stream of TrueType `program` (ISO 32000-2:2020, 9.9).
///
/// # Errors
///
/// Never in practice: on a number out of range.
fn program_stream(program: &[u8]) -> Made<Vec<u8>> {
    let data = zlib(program)?;
    Ok([
        format!(
            "<< /Length1 {} /Filter /FlateDecode /Length {} >>\nstream\n",
            program.len(),
            data.len()
        )
        .as_bytes(),
        &data,
        b"\nendstream",
    ]
    .concat())
}

/// Appends the `width` lowest bytes of `value`, highest first.
///
/// # Errors
///
/// Never: each byte is masked to fit.
fn put(out: &mut Vec<u8>, value: usize, width: u32) -> Made<()> {
    for place in (0..width).rev() {
        out.push(u8::try_from(
            value.wrapping_shr(place.saturating_mul(8)) & 0xFF,
        )?);
    }
    Ok(())
}

/// Opens `file`, with a decoded limit of `limit` where given, and saves to memory with `options` what `chosen` makes of
/// it, telling `gaps` where given: the bytes the save read.
///
/// # Errors
///
/// When the policy, opening, `chosen` or saving fails.
fn reads_of(
    file: &[u8],
    limit: Option<u64>,
    options: &SaveOptions,
    chosen: fn(&Document) -> Made<Document>,
    gaps: Option<&Gaps>,
) -> Made<u64> {
    let counting = Arc::new(Counting {
        bytes: file.to_vec(),
        read: gaps.map_or_else(Arc::default, |found| Arc::clone(&found.read)),
    });
    let read_at: Arc<dyn ReadAt> = Arc::<Counting>::clone(&counting);
    let policy = limit.map(policy).transpose()?;
    let document = chosen(&Document::open(
        &Source::from_read_at(&read_at, &ReadAtSourceOptions::default())?,
        policy.as_ref(),
        &OpenOptions::default(),
    )?)?;
    counting.read.store(0, Ordering::Relaxed);
    let sink = Sink::in_memory(&MemorySinkOptions::default())?;
    drop(document.save(&sink, gaps.map::<&dyn Progress, _>(|found| found), options)?);
    Ok(counting.read.load(Ordering::Relaxed))
}

/// Applying a redaction to [`chained_xref_file`] under a decoded limit of 1 MiB holds no more than
/// [`CHAINED_XREF_BOUND`].
///
/// The start of its first cross-reference stream and the whole one after it, kept for lookups, together stay within a
/// quarter of the limit (ISO 32000-2:2020, 7.5.8, 12.5.6.23).
///
/// # Panics
///
/// If the file cannot be made or redacted, or the peak is 0 or past [`CHAINED_XREF_BOUND`].
#[test]
fn redaction_chained_xref_is_bounded() {
    let found = redaction_peak(chained_xref_file()).map_err(|error| error.to_string());
    assert!(
        matches!(found, Ok((Ok(()), top)) if (1..=CHAINED_XREF_BOUND).contains(&top)),
        "outcome and peak {found:?}"
    );
}

/// Applying a redaction to [`newer_long_xref_file`] under a decoded limit of 1 MiB holds no more than
/// [`NEWER_LONG_XREF_BOUND`].
///
/// The start kept of its newest cross-reference stream gives way to the whole one before it, so that both stay within a
/// quarter of the limit (ISO 32000-2:2020, 7.5.8, 12.5.6.23).
///
/// # Panics
///
/// If the file cannot be made or redacted, or the peak is 0 or past [`NEWER_LONG_XREF_BOUND`].
#[test]
fn redaction_newer_long_xref_is_bounded() {
    let found = redaction_peak(newer_long_xref_file()).map_err(|error| error.to_string());
    assert!(
        matches!(found, Ok((Ok(()), top)) if (1..=NEWER_LONG_XREF_BOUND).contains(&top)),
        "outcome and peak {found:?}"
    );
}

/// Opens `made` under a decoded limit of 1 MiB, marks part of its first page for redaction and applies the mark: the
/// outcome and the most bytes the application held at once.
///
/// # Errors
///
/// When `made` is an error, or opening or marking the page fails.
fn redaction_peak(made: Made<Vec<u8>>) -> Made<(Result<(), ErrorCode>, usize)> {
    let read_at: Arc<dyn ReadAt> = Arc::new(Counting {
        bytes: made?,
        read: Arc::default(),
    });
    let document = Document::open(
        &Source::from_read_at(&read_at, &ReadAtSourceOptions::default())?,
        Some(&policy(1 << 20_u32)?),
        &OpenOptions::default(),
    )?;
    let mut mark = AddAnnotationOptions::default();
    mark.kind = AnnotationKind::Redact;
    [mark.x, mark.y, mark.width, mark.height] = [0.0_f64, 0.0_f64, 50.0_f64, 50.0_f64];
    drop(
        document
            .page(&PageOptions::default())?
            .add_annotation(None, &mark)?,
    );
    let (result, top) =
        peak(|| document.apply_redactions(None, &ApplyRedactionsOptions::default()));
    Ok((result.map_err(|error| error.code()), top))
}

/// Applying a redaction to [`large_xref_file`] under a decoded limit of 1 MiB reads no more than four times the file.
///
/// Its cross-reference stream, too long to keep whole, keeps the entries at its start once read, not read again for
/// each of the [`LINKS_COUNT`] annotations (ISO 32000-2:2020, 7.5.8, 12.5.6.23).
///
/// # Panics
///
/// If the file cannot be made or redacted, or the redaction reads more than four times the file.
#[test]
fn redaction_reads_large_xref_once() {
    let found = large_xref_file()
        .and_then(|file| {
            let counting = Arc::new(Counting {
                bytes: file.clone(),
                read: Arc::default(),
            });
            let read_at: Arc<dyn ReadAt> = Arc::<Counting>::clone(&counting);
            let document = Document::open(
                &Source::from_read_at(&read_at, &ReadAtSourceOptions::default())?,
                Some(&policy(1 << 20_u32)?),
                &OpenOptions::default(),
            )?;
            let mut mark = AddAnnotationOptions::default();
            mark.kind = AnnotationKind::Redact;
            [mark.x, mark.y, mark.width, mark.height] = [0.0_f64, 0.0_f64, 50.0_f64, 50.0_f64];
            drop(
                document
                    .page(&PageOptions::default())?
                    .add_annotation(None, &mark)?,
            );
            counting.read.store(0, Ordering::Relaxed);
            document.apply_redactions(None, &ApplyRedactionsOptions::default())?;
            Ok((
                counting.read.load(Ordering::Relaxed),
                u64::try_from(file.len())?,
            ))
        })
        .map_err(|error| error.to_string());
    assert!(
        matches!(found, Ok((read, length)) if read <= length.saturating_mul(4)),
        "bytes read {found:?}"
    );
}

/// A file of one page of `streams` content streams, each drawing one form after its own fill colour (ISO 32000-2:2020,
/// 7.8.2, 8.10.1).
///
/// # Errors
///
/// Never: writing to a `String` does not fail.
fn renamed_file(streams: usize) -> Made<Vec<u8>> {
    let mut references = String::new();
    for number in (6_usize..).take(streams) {
        write!(references, " {number} 0 R")?;
    }
    let mut bodies = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 100 100] >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /Contents 4 0 R /Resources << /XObject << /Fm 5 0 R >> >> >>".to_vec(),
        format!("[{references} ]").into_bytes(),
        b"<< /Type /XObject /Subtype /Form /BBox [0 0 10 10] /Length 12 >>\nstream\n0 0 9 9 re f\nendstream".to_vec(),
    ];
    for index in 0..streams {
        let content = format!("{index} 0 0 rg /Fm Do");
        bodies.push(
            format!(
                "<< /Length {} >>\nstream\n{content}\nendstream",
                content.len()
            )
            .into_bytes(),
        );
    }
    Ok(pdf::file("2.0", "\r\n", &bodies))
}

/// Opens `file` with a decoded limit of `limit` and renders its page: the outcome.
///
/// # Errors
///
/// The code of what fails: the policy, opening or the render.
fn rendered(file: Vec<u8>, limit: u64) -> Result<(), ErrorCode> {
    let mut source = BytesSourceOptions::default();
    source.bytes = Arc::new(file);
    let attempt = || -> Result<(), PdfError> {
        let document = Document::open(
            &Source::from_bytes(&source)?,
            Some(&policy(limit)?),
            &OpenOptions::default(),
        )?;
        document
            .page(&PageOptions::default())?
            .render(&dropped()?, None, &RenderOptions::default())
    };
    attempt().map_err(|error| error.code())
}

/// A file of one page whose resources, its own or where `inherited` its parent's, name a Separation space, red at tint
/// 1, and four times `streams` `DeviceRGB` spaces.
///
/// Its `streams` content streams each fill a square in that Separation space (ISO 32000-2:2020, 7.7.3.4, 7.8.2, 7.8.3,
/// 8.6.6.4).
///
/// # Errors
///
/// Never: writing to a `String` does not fail.
fn resources_file(streams: usize, inherited: bool) -> Made<Vec<u8>> {
    let mut spaces = String::new();
    for index in 0..streams.saturating_mul(4) {
        write!(spaces, " /C{index:06} /DeviceRGB")?;
    }
    let mut references = String::new();
    for stream in (4_usize..).take(streams) {
        write!(references, " {stream} 0 R")?;
    }
    let resources = format!(
        " /Resources << /ColorSpace << /CS0 [/Separation /Red /DeviceRGB << /FunctionType 2 /Domain [0 1] /C0 [1 1 1] \
         /C1 [1 0 0] /N 1 >>]{spaces} >> >>"
    );
    let (parent, own) = if inherited {
        (resources.as_str(), "")
    } else {
        ("", resources.as_str())
    };
    let mut bodies = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        format!("<< /Type /Pages /Kids [3 0 R] /Count 1{parent} >>").into_bytes(),
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100]{own} /Contents [{references} ] >>"
        )
        .into_bytes(),
    ];
    for index in 0..streams {
        let content = format!("/CS0 cs 0.5 sc {index} 0 1 1 re f");
        bodies.push(
            format!(
                "<< /Length {} >>\nstream\n{content}\nendstream",
                content.len()
            )
            .into_bytes(),
        );
    }
    Ok(pdf::file("2.0", "\r\n", &bodies))
}

/// A file of one page whose resources name [`RESUMED_STREAMS`] x [`RESUMED_MEMBERS`] graphics state parameter
/// dictionaries, each padded by [`RESUMED_PAD`] bytes.
///
/// The `n`th is in Flate object stream `n` mod [`RESUMED_STREAMS`]: read in number order, every stream is read on in
/// turn (ISO 32000-2:2020, 7.5.7, 7.5.8, 8.4.5).
///
/// # Errors
///
/// Never in practice: on a number out of range.
fn resumed_file() -> Made<Vec<u8>> {
    let pad = "a".repeat(RESUMED_PAD);
    let total = RESUMED_STREAMS.saturating_mul(RESUMED_MEMBERS);
    let first = total.saturating_add(4);
    let mut offsets = vec![String::new(); RESUMED_STREAMS];
    let mut texts = vec![String::new(); RESUMED_STREAMS];
    let mut names = String::new();
    let mut packed = Vec::new();
    for (index, number) in (4_usize..).take(total).enumerate() {
        let stream = index.checked_rem(RESUMED_STREAMS).ok_or("a stream")?;
        let text = texts.get_mut(stream).ok_or("a stream")?;
        write!(
            offsets.get_mut(stream).ok_or("a stream")?,
            "{number} {} ",
            text.len()
        )?;
        writeln!(text, "<< /Type /ExtGState /LW {index} /Pad ({pad}) >>")?;
        write!(names, " /G{index} {number} 0 R")?;
        let place = u16::try_from(index.checked_div(RESUMED_STREAMS).ok_or("a place")?)?;
        packed.push((number, first.saturating_add(stream), place));
    }
    let mut plain = vec![
        (1_u32, b"<< /Type /Catalog /Pages 2 0 R >>".to_vec()),
        (2, b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec()),
        (
            3,
            format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 10 10] /Resources << /ExtGState <<{names} >> >> >>")
                .into_bytes(),
        ),
    ];
    for (number, (head, text)) in (first..).zip(offsets.iter().zip(&texts)) {
        let data = zlib(format!("{head}{text}").as_bytes())?;
        plain.push((
            u32::try_from(number)?,
            [
                format!(
                    "<< /Type /ObjStm /N {RESUMED_MEMBERS} /First {} /Filter /FlateDecode /Length {} >>\nstream\n",
                    head.len(),
                    data.len()
                )
                .as_bytes(),
                &data,
                b"\nendstream",
            ]
            .concat(),
        ));
    }
    cross_referenced(
        plain,
        &packed,
        first.saturating_add(RESUMED_STREAMS).saturating_add(1),
    )
}

/// A Flate stream of a sampled function of [`SHADED_SAMPLES`] RGB samples, each byte `byte` (ISO 32000-2:2020, 7.4.4,
/// 7.10.2).
///
/// # Errors
///
/// Never in practice: on a number out of range.
fn sampled_tint(byte: u8) -> Made<Vec<u8>> {
    let samples = zlib(&vec![byte; SHADED_SAMPLES.saturating_mul(3)])?;
    Ok([
        format!(
            "<< /FunctionType 0 /Domain [0 1] /Range [0 1 0 1 0 1] /Size [{SHADED_SAMPLES}] /BitsPerSample 8 /Filter \
             /FlateDecode /Length {} >>\nstream\n",
            samples.len()
        )
        .as_bytes(),
        &samples,
        b"\nendstream",
    ]
    .concat())
}

/// Saving a file whose members are read from four object streams in turn, each stream's two predictor rows 4 MiB, holds
/// no more than [`PREDICTED_BOUND`] (ISO 32000-2:2020, 7.4.4.4, 7.5.7).
///
/// # Panics
///
/// If the file cannot be made or saved, or the peak is 0 or past [`PREDICTED_BOUND`].
#[test]
fn save_of_members_behind_predictors_is_bounded() {
    let found = predicted_file()
        .map_err(|error| error.to_string())
        .map(|file| saved_peak(file, &SaveOptions::default(), kept));
    assert!(matches!(&found, Ok((Ok(()), _))), "outcome {found:?}");
    let top = found.map_or(0, |(_, bytes)| bytes);
    assert!((1..=PREDICTED_BOUND).contains(&top), "peak {top} bytes");
}

/// Opens `file`, with a decoded limit of `limit` where given, and saves it to memory with `options`, telling progress.
///
/// The bytes the save read, the most it read before a report, between two or after the last, and the reports.
///
/// # Errors
///
/// When the policy, opening or saving fails.
fn save_progress(file: &[u8], limit: Option<u64>, options: &SaveOptions) -> Made<(u64, u64, u64)> {
    let gaps = Gaps::default();
    let read = reads_of(
        file,
        limit,
        options,
        |document| Ok(document.clone()),
        Some(&gaps),
    )?;
    let after = read.saturating_sub(gaps.last.load(Ordering::Relaxed));
    Ok((
        read,
        gaps.most.load(Ordering::Relaxed).max(after),
        gaps.reports.load(Ordering::Relaxed),
    ))
}

/// Opens `file`, with a decoded limit of `limit` where given, and saves it to memory with `options`: the bytes the save
/// read.
///
/// # Errors
///
/// When the policy, opening or saving fails.
fn save_reads(file: &[u8], limit: Option<u64>, options: &SaveOptions) -> Made<u64> {
    reads_of(file, limit, options, |document| Ok(document.clone()), None)
}

/// A file of one page choosing a fill and a stroke pattern and a font, each by a name of [`CHOSEN_NAME`] bytes, then
/// saving [`CHOSEN_SAVES`] states (ISO 32000-2:2020, 8.4.2, 8.6.8, 9.3.1).
fn saved_choices_file() -> Vec<u8> {
    let name = |letter: &str| letter.repeat(CHOSEN_NAME);
    let content = format!(
        "/Pattern cs /{} scn /Pattern CS /{} SCN BT /{} 12 Tf ET\n{}0 0 1 rg 0 0 5 5 re f",
        name("A"),
        name("B"),
        name("C"),
        "q\n".repeat(CHOSEN_SAVES)
    );
    pdf::file(
        "2.0",
        "\r\n",
        &[
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 100 100] >>".to_vec(),
            b"<< /Type /Page /Parent 2 0 R /Contents 4 0 R /Resources << >> >>".to_vec(),
            format!(
                "<< /Length {} >>\nstream\n{content}\nendstream",
                content.len()
            )
            .into_bytes(),
        ],
    )
}

/// Opens `file` and saves it with `options` to the sink `made` makes: the outcome and the most bytes held allocated at
/// once.
fn saved_peak(
    file: Vec<u8>,
    options: &SaveOptions,
    made: fn() -> Result<Sink, PdfError>,
) -> (Result<(), ErrorCode>, usize) {
    let mut source = BytesSourceOptions::default();
    source.bytes = Arc::new(file);
    peak(|| {
        let attempt = || -> Result<(), PdfError> {
            let document =
                Document::open(&Source::from_bytes(&source)?, None, &OpenOptions::default())?;
            let sink = made()?;
            drop(document.save(&sink, None, options)?);
            Ok(())
        };
        attempt().map_err(|error| error.code())
    })
}

/// Saves with `options`, under a decoded limit of `limit` where given, the files `made` makes of a quarter of `many`
/// parts and of `many`.
///
/// The most bytes the larger may read, four times what the smaller read and the larger file once more, then what the
/// larger read, the most before a report, between two or after the last, and the reports.
///
/// # Errors
///
/// When `made` or a save fails.
fn scaled_reads<F>(
    made: F,
    many: usize,
    limit: Option<u64>,
    options: &SaveOptions,
) -> Made<(u64, (u64, u64, u64))>
where
    F: Fn(usize) -> Made<Vec<u8>>,
{
    let few = made(many.checked_div(4).unwrap_or_default())?;
    let larger = made(many)?;
    Ok((
        save_reads(&few, limit, options)?
            .saturating_mul(4)
            .saturating_add(u64::try_from(larger.len())?),
        save_progress(&larger, limit, options)?,
    ))
}

/// Asserts that saving with `options` the file `made` makes of `many` parts reads at most four times the bytes saving
/// one of a quarter as many reads, and that file once more.
///
/// The save also reports progress between each two of its parts: the work of a part does not grow with the others.
///
/// # Panics
///
/// If a file cannot be made or saved, the larger reads nothing or past its bound, or it reports progress fewer than
/// `many` - 1 times.
fn scaled_within<F>(made: F, many: usize, options: &SaveOptions)
where
    F: Fn(usize) -> Made<Vec<u8>>,
{
    let between = u64::try_from(many.saturating_sub(1)).unwrap_or(u64::MAX);
    let found = scaled_reads(made, many, None, options).map_err(|error| error.to_string());
    assert!(
        matches!(
            found,
            Ok((most, (read, _, reports))) if (1..=most).contains(&read) && reports >= between
        ),
        "the most bytes to read, then bytes read, the most between reports and the reports {found:?}"
    );
}

/// A file of one page whose resources name a `DefaultRGB` of a `CalRGB` space and list [`SCOPE_FORMS`] forms and their
/// images, and that draws each form.
///
/// Each form draws its own 1 x 1 `DeviceRGB` image by resources of its own naming one colour space dictionary they
/// share, of that `DefaultRGB` and [`SCOPE_SPACES`] `DeviceRGB` spaces (ISO 32000-2:2020, 7.8.3, 8.6.5.6, 8.9.5,
/// 8.10.1).
///
/// # Errors
///
/// Never in practice: on a number out of range.
fn scopes_file() -> Made<Vec<u8>> {
    let calibrated = "[/CalRGB << /WhitePoint [0.9505 1 1.089] /Gamma [2.2 2.2 2.2] >>]";
    let mut spaces = format!("<< /DefaultRGB {calibrated}");
    for index in 0..SCOPE_SPACES {
        write!(spaces, " /X{index} /DeviceRGB")?;
    }
    spaces.push_str(" >>");
    let drawn = "q 10 0 0 10 0 0 cm /Im Do Q";
    let (mut content, mut listed, mut parts) = (String::new(), String::new(), Vec::new());
    for (index, form) in (0..SCOPE_FORMS).zip((7_usize..).step_by(3)) {
        let (resources, image) = (form.saturating_add(1), form.saturating_add(2));
        write!(content, "/F{index} Do ")?;
        write!(listed, " /Im{index} {image} 0 R /F{index} {form} 0 R")?;
        parts.extend([
            format!(
                "<< /Type /XObject /Subtype /Form /BBox [0 0 100 100] /Resources {resources} 0 R /Length {} >>\nstream\n\
                 {drawn}\nendstream",
                drawn.len()
            )
            .into_bytes(),
            format!("<< /ColorSpace 6 0 R /XObject << /Im {image} 0 R >> >>").into_bytes(),
            [
                b"<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Length 3 \
                  >>\nstream\n"
                    .as_slice(),
                &[u8::try_from(index)?, 0x40, 0xC0],
                b"\nendstream",
            ]
            .concat(),
        ]);
    }
    let mut bodies = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R /Resources 5 0 R >>"
            .to_vec(),
        format!(
            "<< /Length {} >>\nstream\n{content}\nendstream",
            content.len()
        )
        .into_bytes(),
        format!("<< /ColorSpace << /DefaultRGB {calibrated} >> /XObject <<{listed} >> >>")
            .into_bytes(),
        spaces.into_bytes(),
    ];
    bodies.extend(parts);
    Ok(pdf::file("2.0", "\r\n", &bodies))
}

/// A file of [`SECTION_PAGES`] pages, kids of its one page tree node, numbered last before its Flate cross-reference
/// stream of `size` entries, the others free (ISO 32000-2:2020, 7.5.8.3, 7.7.3.2).
///
/// # Errors
///
/// If `size` leaves no entry for an object, or an offset passes `u32::MAX`.
fn sectioned_file(size: usize) -> Made<Vec<u8>> {
    let xref = size.saturating_sub(1);
    let pages = xref.saturating_sub(SECTION_PAGES)..xref;
    let mut kids = String::new();
    for number in pages.clone() {
        write!(kids, " {number} 0 R")?;
    }
    let mut objects = vec![
        (1, b"<< /Type /Catalog /Pages 2 0 R >>".to_vec()),
        (
            2,
            format!(
                "<< /Type /Pages /Kids [{kids} ] /Count {SECTION_PAGES} /MediaBox [0 0 10 10] >>"
            )
            .into_bytes(),
        ),
    ];
    objects.extend(pages.map(|number| (number, b"<< /Type /Page /Parent 2 0 R >>".to_vec())));
    let mut file = b"%PDF-1.7\n".to_vec();
    let mut offsets = vec![None; size];
    for (number, body) in objects {
        *offsets.get_mut(number).ok_or("an entry")? = Some(file.len());
        file.extend_from_slice(format!("{number} 0 obj\n").as_bytes());
        file.extend(body);
        file.extend_from_slice(b"\nendobj\n");
    }
    let start = file.len();
    *offsets.get_mut(xref).ok_or("an entry")? = Some(start);
    let mut table = Vec::new();
    for offset in offsets {
        // Type 1 at its offset, else free (7.5.8.3).
        let (kind, field) = offset.map_or((0, 0), |at| (1, at));
        let value = u32::try_from(field)?;
        table.push(kind);
        for shift in [24_u32, 16, 8, 0] {
            table.push(u8::try_from(value.wrapping_shr(shift) & 0xFF)?);
        }
        table.extend_from_slice(&[0, 0]);
    }
    let data = zlib(&table)?;
    file.extend_from_slice(
        format!(
            "{xref} 0 obj\n<< /Type /XRef /Size {size} /W [1 4 2] /Root 1 0 R /Filter /FlateDecode /Length {} >>\nstream\n",
            data.len()
        )
        .as_bytes(),
    );
    file.extend(data);
    file.extend_from_slice(format!("\nendstream\nendobj\nstartxref\n{start}\n%%EOF\n").as_bytes());
    Ok(file)
}

/// A file of one page whose resources name a `DefaultRGB` of a `CalRGB` space and list two axial shadings, the first by
/// reference, the second given directly.
///
/// Each shading is in a Separation space over `DeviceRGB` of its own whose tint is a sampled function of
/// [`SHADED_SAMPLES`] RGB samples, and the page paints each in half of it (ISO 32000-2:2020, 7.10.2, 8.6.5.6, 8.6.6.4,
/// 8.7.4.5.3).
///
/// # Errors
///
/// Never in practice: on a number out of range.
fn shaded_tints_file() -> Made<Vec<u8>> {
    let content = "q 0 0 50 50 re W n /ShA sh Q q 0 50 50 50 re W n /ShB sh Q";
    Ok(pdf::file("2.0", "\r\n", &[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R /Resources 5 0 R >>".to_vec(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()).into_bytes(),
        format!(
            "<< /ColorSpace << /DefaultRGB [/CalRGB << /WhitePoint [0.9505 1 1.089] >>] >> /Shading << /ShA 6 0 R /ShB {} \
             >> >>",
            axial(9)
        )
        .into_bytes(),
        axial(7).into_bytes(),
        b"[/Separation /A /DeviceRGB 8 0 R]".to_vec(),
        sampled_tint(0x80)?,
        b"[/Separation /B /DeviceRGB 10 0 R]".to_vec(),
        sampled_tint(0x40)?,
    ]))
}

/// A file of one page that draws [`CATEGORY_FORMS`] forms, each by resources of its own choosing Separation space A,
/// then drawing a form of its own, which fills in that colour.
///
/// Each then chooses Separation space B by resources of its own: all resources name one colour space dictionary of A, B
/// and [`CATEGORY_SPACES`] `DeviceRGB` spaces (ISO 32000-2:2020, 7.8.3, 8.6.6.4, 8.6.8, 8.10.1).
///
/// # Errors
///
/// Never: writing to a `String` does not fail.
fn shared_category_file() -> Made<Vec<u8>> {
    let separation = |name: &str, last: &str| {
        format!(
            "[/Separation /{name} /DeviceRGB << /FunctionType 2 /Domain [0 1] /C0 [1 1 1] /C1 [{last}] /N 1 >>]"
        )
    };
    let mut spaces = format!(
        "<< /CS0 {} /CS1 {}",
        separation("A", "1 0 0"),
        separation("B", "0 0 1")
    );
    for index in 0..CATEGORY_SPACES {
        write!(spaces, " /X{index} /DeviceRGB")?;
    }
    spaces.push_str(" >>");
    let form = |content: &str, resources: usize| {
        format!(
            "<< /Type /XObject /Subtype /Form /BBox [0 0 100 100] /Resources {resources} 0 R /Length {} >>\nstream\n\
             {content}\nendstream",
            content.len()
        )
        .into_bytes()
    };
    let (mut content, mut listed, mut parts) = (String::new(), String::new(), Vec::new());
    for (index, inner) in (0..CATEGORY_FORMS).zip((7_usize..).step_by(4)) {
        let (inner_resources, outer, outer_resources) = (
            inner.saturating_add(1),
            inner.saturating_add(2),
            inner.saturating_add(3),
        );
        write!(content, "/G{index} Do ")?;
        write!(listed, " /G{index} {outer} 0 R")?;
        parts.extend([
            form("0 0 1 1 re f /CS1 cs 0.3 sc 0 0 2 2 re f", inner_resources),
            b"<< /ColorSpace 6 0 R >>".to_vec(),
            form("/CS0 cs 0.5 sc /F Do", outer_resources),
            format!("<< /ColorSpace 6 0 R /XObject << /F {inner} 0 R >> >>").into_bytes(),
        ]);
    }
    let mut bodies = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R /Resources 5 0 R >>"
            .to_vec(),
        format!(
            "<< /Length {} >>\nstream\n{content}\nendstream",
            content.len()
        )
        .into_bytes(),
        format!("<< /XObject <<{listed} >> >>").into_bytes(),
        spaces.into_bytes(),
    ];
    bodies.extend(parts);
    Ok(pdf::file("2.0", "\r\n", &bodies))
}

/// A file of one page showing a glyph of each of [`SHARING_FONTS`] Type 3 fonts, which share one indirect resource
/// dictionary.
///
/// That dictionary holds a Separation space, red at tint 1, and a property list of an array of [`SHARED_NUMBERS`]
/// numbers, each glyph filling a square in that space (ISO 32000-2:2020, 7.8.3, 8.6.6.4, 9.6.4, 14.6.2).
///
/// # Errors
///
/// Never: writing to a `String` does not fail.
fn shared_glyph_resources_file() -> Made<Vec<u8>> {
    let glyph = "100 0 d0 /CS0 cs 1 sc 0 0 100 100 re f";
    let numbers = vec!["0"; SHARED_NUMBERS].join(" ");
    let (mut fonts, mut content) = (String::new(), String::from("BT"));
    let mut held = Vec::new();
    for (index, font) in (6_usize..).step_by(2).take(SHARING_FONTS).enumerate() {
        let procedure = font.saturating_add(1);
        write!(fonts, " /F{index} {font} 0 R")?;
        write!(content, " /F{index} 10 Tf (a) Tj")?;
        held.push(
            format!(
                "<< /Type /Font /Subtype /Type3 /FontBBox [0 0 100 100] /FontMatrix [0.01 0 0 0.01 0 0] /CharProcs \
                 << /a {procedure} 0 R >> /Encoding << /Type /Encoding /Differences [97 /a] >> /FirstChar 97 \
                 /LastChar 97 /Widths [100] /Resources 5 0 R >>"
            )
            .into_bytes(),
        );
        held.push(
            format!("<< /Length {} >>\nstream\n{glyph}\nendstream", glyph.len()).into_bytes(),
        );
    }
    content.push_str(" ET");
    let mut bodies = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources << /Font <<{fonts} >> >> /Contents 4 0 R \
             >>"
        )
        .into_bytes(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()).into_bytes(),
        format!(
            "<< /ColorSpace << /CS0 [/Separation /Red /DeviceRGB << /FunctionType 2 /Domain [0 1] /C0 [1 1 1] /C1 \
             [1 0 0] /N 1 >>] >> /Properties << /P0 << /Numbers [{numbers}] >> >> >>"
        )
        .into_bytes(),
    ];
    bodies.extend(held);
    Ok(pdf::file("2.0", "\r\n", &bodies))
}

/// A file of [`SHARING_PAGES`] pages, each filling in RGB and drawing a 1 x 1 grey image.
///
/// Their resources, given directly, hold a `CalRGB` space named `space` and one dictionary of [`IMAGE_NAMES`] names of
/// that image (ISO 32000-2:2020, 7.8.3, 8.6.5.6, 8.9.5).
///
/// # Errors
///
/// Never: writing to a `String` does not fail.
fn shared_images_file(space: &str) -> Made<Vec<u8>> {
    let mut kids = String::new();
    for number in (6_usize..).take(SHARING_PAGES) {
        write!(kids, " {number} 0 R")?;
    }
    let mut names = String::new();
    for index in 0..IMAGE_NAMES {
        write!(names, " /Im{index} 4 0 R")?;
    }
    let content = "0.9 0.2 0.1 rg 10 10 80 80 re f q 50 0 0 50 0 0 cm /Im0 Do Q";
    let page = format!(
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources << /ColorSpace << /{space} [/CalRGB \
         << /WhitePoint [0.9505 1 1.089] /Gamma [2.2 2.2 2.2] >>] >> /XObject 3 0 R >> /Contents 5 0 R >>"
    );
    let mut bodies = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        format!("<< /Type /Pages /Kids [{kids} ] /Count {SHARING_PAGES} >>").into_bytes(),
        format!("<<{names} >>").into_bytes(),
        b"<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8 /Length 1 >>\n\
          stream\n\x80\nendstream"
            .to_vec(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()).into_bytes(),
    ];
    bodies.extend(iter::repeat_with(|| page.clone().into_bytes()).take(SHARING_PAGES));
    Ok(pdf::file("2.0", "\r\n", &bodies))
}

/// A file of [`SHEAR_PAGES`] pages, each drawing in a matrix of its own a chain of [`SHEAR_LEVELS`] forms.
///
/// Each form but the last draws the next twice, once sheared by a power of 2 of its own, and the last a 64 x 64 image
/// 16 pt a side: in as many matrices as the chain has ways down (ISO 32000-2:2020, 8.3.4, 8.9.5.1, 8.10.1).
///
/// # Errors
///
/// Never in practice: on a number out of range.
fn shear_tree_file() -> Made<Vec<u8>> {
    let levels = usize::try_from(SHEAR_LEVELS)?;
    let stream = |entries: &str, data: &[u8]| {
        [
            format!("<< {entries}/Length {} >>\nstream\n", data.len()).as_bytes(),
            data,
            b"\nendstream",
        ]
        .concat()
    };
    let form = "/Type /XObject /Subtype /Form /BBox [0 0 100 100] /Resources";
    let first = levels.saturating_add(4);
    let kids = (first..)
        .step_by(2)
        .take(SHEAR_PAGES)
        .map(|page| format!("{page} 0 R"))
        .collect::<Vec<_>>()
        .join(" ");
    let mut bodies = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        format!("<< /Type /Pages /Kids [{kids}] /Count {SHEAR_PAGES} >>").into_bytes(),
        stream(
            "/Type /XObject /Subtype /Image /Width 64 /Height 64 /ColorSpace /DeviceGray /BitsPerComponent 8 ",
            &[0x80; 0x1000],
        ),
    ];
    for (level, power) in (0..SHEAR_LEVELS.saturating_sub(1)).zip(17_u32..) {
        // 2 to the -power, exactly: 5 to the power, over 10 to the power.
        let digits = 5_u128.checked_pow(power).ok_or("a power")?;
        let shear = format!("0.{digits:0>width$}", width = usize::try_from(power)?);
        let next = usize::try_from(level)?.saturating_add(5);
        bodies.push(stream(
            &format!("{form} << /XObject << /F {next} 0 R >> >> "),
            format!("q /F Do Q q 1 0 {shear} 1 0 0 cm /F Do Q").as_bytes(),
        ));
    }
    bodies.push(stream(
        &format!("{form} << /XObject << /Im 3 0 R >> >> "),
        b"q 16 0 0 16 0 0 cm /Im Do Q",
    ));
    for (page, scale) in (first..).step_by(2).zip(1..=SHEAR_PAGES) {
        bodies.push(
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources << /XObject << /F 4 0 R >> >> \
                 /Contents {} 0 R >>",
                page.saturating_add(1)
            )
            .into_bytes(),
        );
        bodies.push(stream("", format!("1 0 0 {scale} 0 0 cm /F Do").as_bytes()));
    }
    Ok(pdf::file("2.0", "\r\n", &bodies))
}

/// A file of one page showing a Type 3 glyph, filling `1 0 0 sc`, after one `Tf` in [`SPACED_USES`] `CalRGB` spaces,
/// each turning it another grey.
///
/// The font, given directly where `direct`, else by reference, also holds an array of [`SPACED_ARRAY`] integers
/// (ISO 32000-2:2020, 8.6.5.3, 9.6.4).
///
/// # Errors
///
/// Never: writing to a `String` does not fail.
fn spaced_font_file(direct: bool) -> Made<Vec<u8>> {
    let mut array = String::new();
    for index in 0..SPACED_ARRAY {
        write!(array, " {index}")?;
    }
    let (mut spaces, mut content) = (String::new(), String::from("BT /F1 1 Tf\n"));
    for index in 0..SPACED_USES {
        let green = index.saturating_add(1);
        write!(
            spaces,
            "/C{index} [/CalRGB << /WhitePoint [0.9505 1 1.089] /Matrix [0 0.{green:04} 0 0 1 0 0 0 1] >>] "
        )?;
        writeln!(content, "/C{index} cs (a) Tj")?;
    }
    content.push_str("ET");
    let font = format!(
        "<< /Type /Font /Subtype /Type3 /FontBBox [0 0 1 1] /FontMatrix [1 0 0 1 0 0] /CharProcs 5 0 R /Encoding \
         << /Differences [97 /a] >> /FirstChar 97 /LastChar 97 /Widths [1] /J [{array} ] >>"
    );
    let listed = if direct {
        font.clone()
    } else {
        String::from("7 0 R")
    };
    Ok(pdf::file("2.0", "\r\n", &[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 100 100] >>".to_vec(),
        format!(
            "<< /Type /Page /Parent 2 0 R /Contents 4 0 R /Resources << /Font << /F1 {listed} >> /ColorSpace \
             << {spaces}>> >> >>"
        )
        .into_bytes(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()).into_bytes(),
        b"<< /a 6 0 R >>".to_vec(),
        b"<< /Length 28 >>\nstream\n0 0 d0 1 0 0 sc 0 0 1 1 re f\nendstream".to_vec(),
        font.into_bytes(),
    ]))
}

/// Opens the corpus file `name` from a source counting the bytes read, with a decoded limit of `limit`, and saves it to
/// a sink dropping the output with `options`, or without renders every page.
///
/// The outcome, the bytes read and the bytes allocated.
///
/// # Errors
///
/// When the file cannot be read, or the policy or opening fails.
fn spent(
    name: &str,
    limit: u64,
    options: Option<&SaveOptions>,
) -> Made<(Result<(), ErrorCode>, u64, usize)> {
    let counting = Arc::new(Counting {
        bytes: fs::read(format!(
            "{}/../corpus/optimize/{name}",
            env!("CARGO_MANIFEST_DIR")
        ))?,
        read: Arc::default(),
    });
    let read_at: Arc<dyn ReadAt> = Arc::<Counting>::clone(&counting);
    let document = Document::open(
        &Source::from_read_at(&read_at, &ReadAtSourceOptions::default())?,
        Some(&policy(limit)?),
        &OpenOptions::default(),
    )?;
    counting.read.store(0, Ordering::Relaxed);
    let (outcome, bytes) = allocated(|| -> Result<(), PdfError> {
        if let Some(chosen) = options {
            drop(document.save(&dropped()?, None, chosen)?);
        } else {
            for index in 0..document.page_count()? {
                let mut page = PageOptions::default();
                page.index = index;
                document
                    .page(&page)?
                    .render(&dropped()?, None, &RenderOptions::default())?;
            }
        }
        Ok(())
    });
    Ok((
        outcome.map_err(|error| error.code()),
        counting.read.load(Ordering::Relaxed),
        bytes,
    ))
}

/// A file of one page whose resources name [`STATES`] distinct graphics state parameter dictionaries in
/// [`packed_states`].
///
/// # Errors
///
/// Never in practice: on a number out of range.
fn states_file() -> Made<Vec<u8>> {
    let members: Vec<String> = (0..STATES)
        .map(|index| format!("<< /Type /ExtGState /LW {index} >>"))
        .collect();
    packed_states(&members)
}

/// Subsetting the fonts of [`flat_tree_file`] reads in proportion to its pages and reports progress between them
/// (ISO 32000-2:2020, 7.7.3.4, 9.9).
#[test]
fn subset_flat_tree_is_bounded() {
    scaled_within(
        flat_tree_file,
        FLAT_PAGES,
        &optimized(Optimization::SubsetFonts),
    );
}

/// Subsetting the font of [`font_grid_file`], whose forms are each drawn under each of its fonts, holds no more than
/// [`GRID_BOUND`] beyond what a plain save holds (ISO 32000-2:2020, 8.10.1, 9.9).
#[test]
fn subset_font_grid_is_bounded() {
    beyond_plain_within(
        font_grid_file(),
        &optimized(Optimization::SubsetFonts),
        GRID_BOUND,
    );
}

/// Subsetting the font of [`padded_font_file`], whose program decodes to just under its decoded limit of
/// [`FONT_LIMIT`], holds no more than [`FONT_BOUND`] beyond what a plain save holds (ISO 32000-2:2020, 9.9).
#[test]
fn subset_font_near_limit_is_bounded() {
    limited_within(
        padded_font_file(),
        FONT_LIMIT,
        &optimized(Optimization::SubsetFonts),
        FONT_BOUND,
        Ok(()),
    );
}

/// Subsetting the fonts of [`hidden_tree_file`], whose hidden forms each draw the next twice, holds no more than
/// [`TREE_SUBSET_BOUND`] beyond what a plain save holds (ISO 32000-2:2020, 8.10.1, 8.11.3.2, 9.9).
#[test]
fn subset_hidden_trees_is_bounded() {
    beyond_plain_within(
        Ok(hidden_tree_file()),
        &optimized(Optimization::SubsetFonts),
        TREE_SUBSET_BOUND,
    );
}

/// Subsetting the font of [`noise_font_file`] holds no more than [`NOISE_BOUND`] beyond what a plain save holds.
///
/// Its program and its subset of noise together fit its decoded limit of [`FONT_LIMIT`] (ISO 32000-2:2020, 9.9;
/// RFC 1951).
#[test]
fn subset_incompressible_font_is_bounded() {
    limited_within(
        noise_font_file(),
        FONT_LIMIT,
        &optimized(Optimization::SubsetFonts),
        NOISE_BOUND,
        Ok(()),
    );
}

/// Subsetting the font of [`overlap_file`] holds no more than [`OVERLAP_BOUND`] beyond what a plain save holds.
///
/// Each of its glyphs shown spans all [`REGION`] bytes of one charstring (ISO 32000-2:2020, 9.9; TN 5176, 5).
#[test]
fn subset_overlapping_charstrings_is_bounded() {
    beyond_plain_within(
        overlap_file(),
        &optimized(Optimization::SubsetFonts),
        OVERLAP_BOUND,
    );
}

/// Subsetting the font of [`padded_members_file`] holds no more than [`PADDED_SUBSET_BOUND`] beyond what a plain save
/// holds.
///
/// Its object stream decodes past its members to near its decoded limit (ISO 32000-2:2020, 7.5.7, 9.9).
#[test]
fn subset_padded_members_are_bounded() {
    limited_within(
        padded_members_file(),
        PADDED_LIMIT,
        &optimized(Optimization::SubsetFonts),
        PADDED_SUBSET_BOUND,
        Ok(()),
    );
}

/// Subsetting the fonts of [`page_members_file`], whose pages and their resources are members of one object stream,
/// reads no more than a plain save does and twice the file (ISO 32000-2:2020, 7.5.7, 9.9).
#[test]
fn subset_page_members_reads_are_bounded() {
    page_members_reads_within(&optimized(Optimization::SubsetFonts));
}

/// Subsetting the fonts of the part of a page split from [`annotated_file`] reads at most twice the bytes a plain save
/// of it reads (ISO 32000-2:2020, 7.5.7, 9.9).
#[test]
fn subset_part_reads_are_bounded() {
    part_reads_within(&optimized(Optimization::SubsetFonts));
}

/// Subsetting the font of [`privates_file`] holds no more than [`PRIVATES_BOUND`] beyond what a plain save holds.
///
/// Its Top DICT names a Private DICT of [`ZEROS`] zeros, then an empty one (ISO 32000-2:2020, 9.9; TN 5176, 4, 9).
#[test]
fn subset_repeated_private_is_bounded() {
    beyond_plain_within(
        privates_file(),
        &optimized(Optimization::SubsetFonts),
        PRIVATES_BOUND,
    );
}

/// A file of one page showing a glyph of a TrueType font whose program holds `table` (ISO 32000-2:2020, 9.6.3, 9.9).
///
/// # Errors
///
/// Never in practice: on a number out of range.
fn table_font_file(table: Vec<u8>) -> Made<Vec<u8>> {
    let content = "BT /F1 10 Tf 10 10 Td (A) Tj ET";
    let [font, descriptor] = truetype_objects(6, 7);
    let program = truetype(table)?;
    Ok(pdf::file("2.0", "\r\n", &[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>"
            .to_vec(),
        font,
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()).into_bytes(),
        descriptor,
        program_stream(&program)?,
    ]))
}

/// A file of one page that draws `forms` forms, each with empty resources of its own filling a square.
///
/// They fill in a Separation space whose tint is a sampled function of `samples` RGB samples stored without a filter,
/// chosen as `colouring` tells (ISO 32000-2:2020, 7.10.2, 8.6.6.4, 8.6.8, 8.10.1).
///
/// # Errors
///
/// Never: writing to a `String` does not fail.
fn tinted_forms_file(forms: usize, samples: usize, colouring: Colouring) -> Made<Vec<u8>> {
    let mut content = String::from(match colouring {
        Colouring::Once => "/CS0 cs 0.5 sc",
        Colouring::Space => "",
        Colouring::Tint => "/CS0 cs",
    });
    let (mut names, mut drawn) = (String::new(), Vec::new());
    for ((index, form), tint) in (6_usize..).take(forms).enumerate().zip((1_u8..=9).cycle()) {
        write!(names, " /Fm{index} {form} 0 R")?;
        match colouring {
            Colouring::Once => {}
            Colouring::Space => content.push_str(" /CS0 cs 0.5 sc"),
            Colouring::Tint => write!(content, " 0.{tint} sc")?,
        }
        write!(content, " /Fm{index} Do")?;
        let square = format!("{index} 0 1 1 re f");
        drawn.push(
            format!(
                "<< /Type /XObject /Subtype /Form /BBox [0 0 100 100] /Resources << >> /Length {} >>\nstream\n\
                 {square}\nendstream",
                square.len()
            )
            .into_bytes(),
        );
    }
    let data = vec![0x80; samples.saturating_mul(3)];
    let mut bodies = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources << /ColorSpace << /CS0 [/Separation /Tint \
             /DeviceRGB 5 0 R] >> /XObject <<{names} >> >> /Contents 4 0 R >>"
        )
        .into_bytes(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()).into_bytes(),
        [
            format!(
                "<< /FunctionType 0 /Domain [0 1] /Range [0 1 0 1 0 1] /Size [{samples}] /BitsPerSample 8 /Length {} \
                 >>\nstream\n",
                data.len()
            )
            .as_bytes(),
            &data,
            b"\nendstream",
        ]
        .concat(),
    ];
    bodies.extend(drawn);
    Ok(pdf::file("2.0", "\r\n", &bodies))
}

/// Asserts that turning grey [`tinted_forms_file`] of four times [`TINTED_FORMS`] forms reads at most four times the
/// bytes one of [`TINTED_FORMS`] reads, and the larger file once more.
///
/// The forms are coloured as `colouring` tells in a tint of `samples` samples, under a decoded limit of `limit` where
/// given. Beyond what one in a tint of one sample reads, it reads at most [`TINT_READS`] times its tint function: that
/// function is not read again for each form drawn in its space.
///
/// # Panics
///
/// If a file cannot be made or saved, or the larger reads past either bound.
fn tinted_forms_within(samples: usize, colouring: Colouring, limit: Option<u64>) {
    let mut options = SaveOptions::default();
    options.color_space = Some(ColorSpace::Gray);
    let many = TINTED_FORMS.saturating_mul(4);
    let tint = samples.saturating_sub(1).saturating_mul(3);
    let found = scaled_reads(
        |forms| tinted_forms_file(forms, samples, colouring),
        many,
        limit,
        &options,
    )
    .and_then(|(most, (read, _, _))| {
        Ok((
            most,
            save_reads(&tinted_forms_file(many, 1, colouring)?, limit, &options)?
                .saturating_add(u64::try_from(tint.saturating_mul(TINT_READS))?),
            read,
        ))
    })
    .map_err(|error| error.to_string());
    assert!(
        matches!(found, Ok((most, tinted, read)) if (1..=most.min(tinted)).contains(&read)),
        "the most bytes to read by the forms, then by the tint, and bytes read {found:?}"
    );
}

/// A TrueType program of glyph 0, empty, and boxes 1 and 2, which its (3, 1) subtable maps U+0041 and U+0042 to, and
/// `table` (ISO/IEC 14496-22, 5.2, 5.3.3, 5.3.4).
///
/// # Errors
///
/// Never: each byte put is masked to fit.
fn truetype(table: Vec<u8>) -> Made<Vec<u8>> {
    // A contour of the four corners of a box `side` units from the origin, on the curve, each delta a byte or none.
    let glyph = |side: u8| {
        vec![
            0, 1, 0, 0, 0, 0, 0, side, 0, side, 0, 3, 0, 0, 0x31, 0x35, 0x33, 0x15, side, side,
            side, 0, 0, 0,
        ]
    };
    let mut cmap = Vec::new();
    // One (3, 1) subtable of format 4: two segments, the first adding -64, the last 0xFFFF.
    for value in [
        0, 1, 3, 1, 0, 12, 4, 32, 0, 4, 4, 1, 0, 0x42, 0xFFFF, 0, 0x41, 0xFFFF, 0xFFC0, 1, 0, 0,
    ] {
        put(&mut cmap, value, 2)?;
    }
    let mut loca = Vec::new();
    for words in [0, 0, 12, 24] {
        put(&mut loca, words, 2)?;
    }
    // Units per em 1000, short offsets.
    let head = [
        [
            0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0x5F, 0x0F, 0x3C, 0xF5, 0, 0, 0x03, 0xE8,
        ]
        .as_slice(),
        &[0; 34],
    ]
    .concat();
    let tables = [
        (b"cmap", cmap),
        (b"glyf", [glyph(200), glyph(100)].concat()),
        (b"head", head),
        (b"loca", loca),
        (b"maxp", vec![0, 0, 0x50, 0, 0, 3]),
        (b"zpad", table),
    ];
    let mut font = Vec::new();
    // Version 1, then the search fields of six tables.
    for (value, width) in [(0x1_0000, 4), (tables.len(), 2), (64, 2), (2, 2), (32, 2)] {
        put(&mut font, value, width)?;
    }
    let directory = tables.len().saturating_mul(16).saturating_add(12);
    let mut body = Vec::new();
    for (tag, data) in tables {
        font.extend_from_slice(tag);
        for value in [0, directory.saturating_add(body.len()), data.len()] {
            put(&mut font, value, 4)?;
        }
        body.extend(data);
        body.resize(body.len().saturating_add(3) & !3, 0);
    }
    font.extend(body);
    Ok(font)
}

/// A TrueType font, `WinAnsiEncoding`, whose descriptor is object `descriptor`, and that descriptor, naming its
/// program object `program` (ISO 32000-2:2020, 9.6.3, 9.8.1).
fn truetype_objects(descriptor: usize, program: usize) -> [Vec<u8>; 2] {
    [
        format!(
            "<< /Type /Font /Subtype /TrueType /BaseFont /Padded /FirstChar 65 /LastChar 66 /Widths [1000 1000] \
             /Encoding /WinAnsiEncoding /FontDescriptor {descriptor} 0 R >>"
        ),
        format!(
            "<< /Type /FontDescriptor /FontName /Padded /Flags 32 /FontBBox [0 0 1000 1000] /ItalicAngle 0 /Ascent 800 \
             /Descent 0 /CapHeight 800 /StemV 80 /FontFile2 {program} 0 R >>"
        ),
    ]
    .map(String::into_bytes)
}

/// A file of one page whose resources name each of [`NAMED_SPACES`] Separation spaces twice, its tint a sampled
/// function of [`NAMED_SAMPLES`] RGB samples.
///
/// The page chooses each space by one name for filling and by the other for stroking before drawing a form of its own
/// that paints in both (ISO 32000-2:2020, 7.10.2, 8.6.6.4, 8.10.1).
///
/// # Errors
///
/// Never in practice: on a number out of range.
fn twice_named_file() -> Made<Vec<u8>> {
    let paint = "1 sc 1 SC 0 0 10 10 re B";
    let (mut spaces, mut names, mut content) = (String::new(), String::new(), String::new());
    let mut held = Vec::new();
    for (index, space) in (5_usize..).step_by(3).take(NAMED_SPACES).enumerate() {
        let (function, form) = (space.saturating_add(1), space.saturating_add(2));
        write!(spaces, " /A{index} {space} 0 R /B{index} {space} 0 R")?;
        write!(names, " /Fm{index} {form} 0 R")?;
        write!(content, "/A{index} cs /B{index} CS /Fm{index} Do ")?;
        held.push(format!("[/Separation /S{index} /DeviceRGB {function} 0 R]").into_bytes());
        let samples = zlib(&vec![u8::try_from(index)?; NAMED_SAMPLES.saturating_mul(3)])?;
        held.push(
            [
                format!(
                    "<< /FunctionType 0 /Domain [0 1] /Range [0 1 0 1 0 1] /Size [{NAMED_SAMPLES}] /BitsPerSample 8 \
                     /Filter /FlateDecode /Length {} >>\nstream\n",
                    samples.len()
                )
                .as_bytes(),
                &samples,
                b"\nendstream",
            ]
            .concat(),
        );
        held.push(
            format!(
                "<< /Type /XObject /Subtype /Form /BBox [0 0 10 10] /Resources << >> /Length {} >>\nstream\n\
                 {paint}\nendstream",
                paint.len()
            )
            .into_bytes(),
        );
    }
    let mut bodies = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources << /ColorSpace <<{spaces} >> /XObject \
             <<{names} >> >> /Contents 4 0 R >>"
        )
        .into_bytes(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()).into_bytes(),
    ];
    bodies.extend(held);
    Ok(pdf::file("2.0", "\r\n", &bodies))
}

/// A file of one page that draws two forms, the second first, each by resources of its own.
///
/// Those name directly a colour space dictionary of a `DefaultRGB` of a `CalRGB` space and [`TWO_STRINGS`] strings of
/// [`TWO_STRING`] bytes, and list an image of one RGB pixel, which only the second draws (ISO 32000-2:2020, 7.8.3,
/// 8.6.5.6, 8.9.5, 8.10.1).
///
/// # Errors
///
/// Never: writing to a `String` does not fail.
fn two_forms_file() -> Made<Vec<u8>> {
    let text = "a".repeat(TWO_STRING);
    let form = |content: &str, tag: char| -> Made<Vec<u8>> {
        let mut spaces = String::from(
            "<< /DefaultRGB [/CalRGB << /WhitePoint [0.9505 1 1.089] /Gamma [2.2 2.2 2.2] >>]",
        );
        for index in 0..TWO_STRINGS {
            write!(spaces, " /{tag}{index} ({text})")?;
        }
        Ok(format!(
            "<< /Type /XObject /Subtype /Form /BBox [0 0 100 100] /Resources << /ColorSpace {spaces} >> \
             /XObject << /Im 7 0 R >> >> /Length {} >>\nstream\n{content}\nendstream",
            content.len()
        )
        .into_bytes())
    };
    let content = "/F2 Do /F1 Do";
    Ok(pdf::file("2.0", "\r\n", &[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R \
          /Resources << /XObject << /F1 5 0 R /F2 6 0 R >> >> >>"
            .to_vec(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()).into_bytes(),
        form("0 0 1 1 re f", 'Y')?,
        form("q 50 0 0 50 0 0 cm /Im Do Q", 'X')?,
        b"<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Length 3 >>\n\
          stream\n\x80\x40\xC0\nendstream"
            .to_vec(),
    ]))
}

/// Cross-reference stream `number` declaring `count` objects from `first`, those of `used` at their offsets, the rest
/// free, after the one at `prev` where given, written to `file` behind `size` objects.
///
/// Where it starts (ISO 32000-2:2020, 7.5.8).
///
/// # Errors
///
/// If an offset in `used` passes `u32::MAX`.
fn xref_section(
    file: &mut Vec<u8>,
    (number, first, count, size): (usize, usize, usize, usize),
    used: &[(usize, usize)],
    prev: Option<usize>,
) -> Made<usize> {
    let start = file.len();
    let mut rows = vec![0_u8; count.saturating_mul(7)];
    for &(object, offset) in used {
        let Some(at) = object.checked_sub(first).filter(|at| *at < count) else {
            continue;
        };
        let value = u32::try_from(offset)?;
        let byte = |shift: u32| u8::try_from(value.wrapping_shr(shift) & 0xFF);
        rows.get_mut(at.saturating_mul(7)..at.saturating_mul(7).saturating_add(7))
            .ok_or("a row")?
            .copy_from_slice(&[1, byte(24)?, byte(16)?, byte(8)?, byte(0)?, 0, 0]);
    }
    let after = prev.map_or_else(String::new, |at| format!(" /Prev {at}"));
    file.extend_from_slice(
        format!(
            "{number} 0 obj\n<< /Type /XRef /Size {size} /W [1 4 2] /Index [{first} {count}]{after} /Root 1 0 R /Length {} >>\nstream\n",
            rows.len()
        )
        .as_bytes(),
    );
    file.extend(rows);
    file.extend_from_slice(b"\nendstream\nendobj\n");
    Ok(start)
}
