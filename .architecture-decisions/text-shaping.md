# Text shaping

## Shaping is written here

Kerning, ligatures and mark placement need a font's OpenType tables applied to the text. This repository does it itself, with no dependency: rustybuzz is archived with a RustSec advisory, and harfrust, swash and allsorts ship Adobe glyph lists, and nothing from Adobe may come in. The price is a shaper to maintain, without the engines that scripts such as the Indic ones need.

## Substitutions that cannot carry the text

A font can replace glyphs so that no code's text gives the characters back in order. Such a substitution is not applied, and the text is drawn as without it: a one-to-many substitution that leaves more glyphs than characters, a ligature with another glyph between its components, or text longer than a `ToUnicode` destination the reader accepts. `blocks` and `search` give every code shown text, U+FFFD where it has none, and do not read `ActualText`, so these glyphs could not read back as drawn; refusing the text would fail calls that worked before shaping existed. The price is that such text looks other than the font's designer meant.
