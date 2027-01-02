# Introduction

StarlightPDF is an open-source PDF library: one Rust core and one API model in Rust, JavaScript and Python.

> No release exists yet. Build from source: see [Installation](/docs/installation). Much of the declared API still fails `NotImplemented`; [Not yet implemented](/docs/reference/unimplemented) lists it.

## What works today

- [Open](/docs/features/open) PDFs from memory, a file or your own reader, including damaged and [encrypted](/docs/features/encryption) ones.
- [Pages](/docs/features/pages): count, boundaries, rotation, cropping, scaling.
- [Combine and split](/docs/features/arrange): insert, reorder, duplicate and extract pages, add blank pages, split by pages or ranges, put several pages on each sheet.
- [Save](/docs/features/save) a rewritten file: compressed, deduplicated, with object streams, subset fonts, downsampled images or in grayscale; decrypted.
- [Render](/docs/features/render) pages to PNG or JPEG.
- [Redaction](/docs/features/redaction): mark areas and remove what lies under them.
- [Annotations](/docs/features/annotations): read, add, change and delete highlights, notes, shapes, ink and links.
- [Text](/docs/features/text): characters and their positions; spans with their font, size and color; edit a paragraph in place; find and replace text.
- [Images](/docs/features/images): draw JPEG, PNG and TIFF files on a page; read the sizes of an image file's frames.
- [Shapes and text](/docs/features/drawing): draw lines, shapes and text, in the standard fonts or your own, on a page; stamp text or an image on many.
- [Metadata](/docs/features/metadata): read and set the info dictionary.
- [Bookmarks](/docs/features/bookmarks): read and add.
- [Objects](/docs/features/objects): raw objects and stream data.

## Languages

| Language                                 | Package                                  | Runs on                                |
| ---------------------------------------- | ---------------------------------------- | -------------------------------------- |
| [Rust](/docs/languages/rust)             | Crate `starlightpdf`                     | Linux, macOS, Windows                  |
| [JavaScript](/docs/languages/javascript) | npm package `starlightpdf` (WebAssembly) | Node.js 24+, browsers                  |
| [Python](/docs/languages/python)         | Wheel `starlightpdf`                     | CPython 3.11+ on Linux, macOS, Windows |

Start with the [Quick start](/docs/quick-start).

## License

Apache-2.0, as are the bundled fallback fonts; the bundled Unicode tables are Unicode-3.0. Use it in open-source and closed-source projects, including commercial ones. When you distribute it, include its `THIRD-PARTY-NOTICES.txt`: see [Installation](/docs/installation#third-party-notices).
