# Redaction

## Meshes under a mark

A mark can meet part of a mesh shading (types 4 to 7), whose data holds each vertex's place and colour. Redaction copies the mesh without each triangle or patch whose control points' hull meets a mark (ISO 32000-2:2020, 8.7.4.5.5 to 8.7.4.5.8), and fails `Unsupported` where the mesh cannot be read or is still drawn where no copy stands for it. An element goes whole: a patch cut along a mark's edge cannot keep its colours, and clipping alone leaves its data in the file. The price is the part of a removed element outside the mark, left unpainted, and refusing a mesh drawn both under a mark and elsewhere.

## The gaps and places removed text leaves

Text after removed glyphs on a line keeps its place only by a gap as wide as they were (ISO 32000-2:2020, 9.4.3, 9.4.4), and with a proportional font that width helps to guess a short name; so do the `Td` or `Tm` of text placed glyph by glyph (9.4.2). Redaction writes the gap only once a glyph that stays, other than a space, is shown after it on the line, merged with the numbers and gaps beside it into one number, one each way where a line mixes writing modes. The positioning operators between two such glyphs around removed ones become one `Td` or `Tm` that goes as far, or none where no such glyph follows in the text object, and a leading they set comes back as `TL` where a later line needs it. A `BT` within a text object is malformed, so from there to `ET` the positioning operators stay and only the gaps follow this rule. The price is that text followed by more on its line still tells its width: moving what follows would change the page, whose look shows that width anyway.

## Spaces and invisible text after removed text

A space that stayed after each removed word would count them, and shifted without its gap it could split a word that stays. But a glyph can paint nothing and still be text: the layer over a scan often uses a font whose every outline is empty, or text rendering mode 3 (ISO 32000-2:2020, 9.3.6), and is what makes the page searchable. So what a glyph reads as decides, not how it looks. A glyph after removed ones goes with them, its advance joining the gap, only where its Unicode value (9.10.2) is white space, every reader paints nothing for it, and no other glyph that stays follows in the same operator. All other text that stays counts as painting, visible or not: it keeps its place, over its scan, with a gap before it only where it follows on the same line. That gap tells the removed width as it does before visible text, and no more than the place of the text itself does. A glyph without a known Unicode value stays, as other readers may read it, and so does a space whose marked content gives other text for it (`ActualText`, 14.9.4) that no mark touches. A mark may touch that content only after the space, so a page where one does is walked twice. The price is that a space shown on its own between a removed word and one that stays is lost from the page's text, and that a space in a font without Unicode values stays, so it may count the removed words and tell their width.

## How far sums are rounded

A merged gap, `Td`, `Tm` or `cm` is a sum of rounded numbers, and its last digits tell which were added: two pairs of letters equally wide would differ in the tenth fraction digit. Redaction writes the numbers of an array it changes to 3 fraction digits: they are in thousandths of the font size (ISO 32000-2:2020, 9.4.3), so what is lost is under a millionth of that size, which shows nowhere. The distances of a merged `Td`, `Tm` or `cm` keep 5 and its other terms 8, as a matrix around them may enlarge them a hundredfold; the noise of a sum is smaller than that. The price is that a page made to be enlarged far beyond that could show a shift.

## The operators around removed content

Producers often give each word its own `q`, `cm`, text object, colour or marked content, so what is left of them counts the removed words and tells their places. Between two things that paint, from the first removal on, redaction drops each `q` to `Q` in which nothing paints any more, each form that lost something and paints nothing any more, each text object left without glyphs, and marked content left empty. What ends before the first removal stays, as it tells nothing and could be a whole page's content. Of the operators that set text state, colour, line style, flatness or rendering intent it keeps the last for each parameter, and only where later content may read it (ISO 32000-2:2020, 8.4.2, 8.4.4, 8.6.8, 9.3.1); several `cm` become one. A changed copy of a resource is made and numbered only for an operator that stays.

These may still count the removed words where they stand outside a dropped `q` to `Q`:

- Marked content with an `MCID`, emptied, as the structure tree counts it anyway.
- `gs`, a `q` or `Q` that stays, and a clipping path. After each the parameters and `cm` start anew (for a clip, only `cm` and flatness): a graphics state dictionary can set the font and read the matrix (8.4.5, 11.6.5.2), and a clip is placed by the matrix. A clipping path no mark meets stays whole, so one drawn around a word can also tell its width.
- Marked-content points, `BX` and `EX`, and comments.
- Spaces in a font without Unicode values.
- The positioning operators after a `BT` within a text object.

So may the resources that dropped operators named, which stay under their names unless redaction changed them. All of these rarely come with each word, and dropping them would mean knowing who else reads them.

## What a touched structure element loses

A structure element can say what its content was in text (`ActualText`, `Alt`, `E`, `Phoneme`, `AF`), in its title (`T`) and in attributes, whose `BBox`, `Width` and `Height` measure it (ISO 32000-2:2020, 14.7.2, 14.7.6, 14.8.5.4). Redaction removes all of these from each element whose own content a mark touches, with the classes (`C`) it names. Its ancestors, which hold other content too, lose only `ActualText`, `Alt`, `E`, `AF` and those three attributes. Property lists of touched marked content lose the same words, `Phoneme` and the three, as an artifact's `BBox` measures it (14.8.2.2.2). The class map stays: a class serves any element that names it, and finding out whether others do means reading the whole tree. The price is that touched elements lose harmless attributes too, such as table spans, as telling them apart would need a list of every owner's; that an ancestor's title may still name what was removed; and that a class only touched elements named stays in the file, tied to none.
