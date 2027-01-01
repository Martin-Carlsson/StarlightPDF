# Rendering

## Fixed point

Floating point can round differently per platform and compiler. The renderer written here computes in fixed-point integers only. Every platform and binding then gives the same pixels, which one conformance suite can name; the price is maths of our own and a limited range.

## RGB blending and CMYK by formula

A page can blend in any colour space, and viewers convert DeviceCMYK through a profile of their choice. Rendering blends in RGB and converts DeviceCMYK by the formula of ISO 32000-2:2020, 10.4.2. No profile ships and every layer has one pixel format; the price is colours that differ from colour-managed viewers.

## Images and text that cannot be read

An image, or its mask, can be in a coding not read. Rendering leaves the image out, with a warning, so a caller loses an image, not the page; under strict it fails `Unsupported`. An image painted without its mask would show what the mask hides. Redaction fails `Unsupported`, as what the image shows could stay behind. The price is a page that comes back blank where that image is all it has, with only a warning to say so.

A file can lack a font's program, its widths or the CMap its text needs. Rendering and `blocks` leave out text they cannot place or read, with a warning, so a caller loses a string, not the page; under strict each such warning, and those below, fails the page.

A simple font, embedded or not, advances by `Widths` under an integral `FirstChar`, else, for a standard font, Acrobat's aliases such as Arial included, by its embedded program's widths, as other readers, else the width in its bundled fallback font of the glyph its program, or else its encoding, selects. A code this gives no width advances, with a warning, by that of the glyph that draws it, its program's or a bundled font's, or by 0 where none does: text may overlap or leave gaps, but it shows. Nothing stands in for a Type 3 font's missing width: without `Widths` its text is left out, and a code without one in the `Widths` given fails `Unsupported`.

A simple font not embedded, or with `Widths` and a program that cannot be used, draws in a bundled fallback font: the standard font's, whose `FontBBox` its glyph boxes reach, else the one its descriptor's flags, weight and italic angle or its name's style words pick. A glyph that font lacks comes, but for a standard font without `Widths`, from the first other bundled font that holds it, a Latin one of its style, then Symbol, then Dingbats, though its style differs. A composite font without a usable program draws, in the bundled font a simple one would, the one character its `ToUnicode` gives a code, and advances by `W` and `DW`: the file itself names the character, so it is no guess, though a wrong map shows a wrong glyph. A code that finds no glyph so draws nothing, clips nothing and still advances, with a warning.

Text in a predefined CMap other than Identity the caller does not supply, or in a Type 3 font without `Widths`, is left out, and so is what follows it until an operator sets the position from the line, as how far it goes is not known. Reading leaves out vertical writing, which it does not support, and what follows it alike.

Redaction takes no stand-in width and fails `Unsupported` on text without one, in a composite font not embedded or in a CMap not supplied, as text it cannot place for certain could stay behind.

The price is shapes, styles and widths that differ from the author's font, and text missing, such as Cyrillic, which no bundled font holds, with only a warning to say so.

## A work limit

A small file can ask for endless drawing, and a callback protects only callers who pass one. Each render has a work limit, which grows with the decoded-data limit up to a ceiling, plus the pixels up to 25 megapixels; past it, `LimitExceeded`. Each pixel output takes work too, so a page asking for more pixels than the limit allows fails at once: a caller who wants it sets `fit` or `resolution`. Each band may redo the first pass's content work, at most the content part of the limit again in all. So up to 25 megapixels a higher resolution fails only where painting many coats per pixel, or content each band repeats, outgrows the limit. A unit is about 5 ns: each kind of work is charged so that its worst input measured costs at most 1.5 times that, a colour space or function by what one conversion through it costs. Untrusted input then ends: the worst hostile page measured took 22 s at 25 megapixels natively, and the worst through WebAssembly in Node 35 s. The price is that the most complex honest pages fail.
