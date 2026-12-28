# Text shaping

## Shaping is written here

Kerning, ligatures, mark placement and Arabic joining need a font's OpenType tables applied to the text, and right-to-left text the Unicode Bidirectional Algorithm (UAX #9). This repository does both itself, with no dependency: rustybuzz is archived with a RustSec advisory, and harfrust, swash and allsorts ship Adobe glyph lists, and nothing from Adobe may come in. The price is a shaper and that algorithm to maintain, without the engines that scripts such as the Indic ones and Syriac need.

## Mirrored characters keep the typed character as their text

In a right-to-left run `(` shows the glyph of `)` (UAX #9, L4). Its code's text is the typed `(`, not the `)` shown, so that `blocks` and `search` give back what was typed. The price is that a font whose codes read as the glyphs they show cannot be used: a standard font fails `Unsupported`, and an edit needs an added `fallback` font even where the text's own font has the glyph.

## Substitutions that cannot carry the text

A font can replace glyphs so that no code's text gives the characters back in order. Such a substitution is not applied, and the text is drawn as without it: a one-to-many substitution that leaves more glyphs than characters, a ligature with another glyph between its components, or text longer than a `ToUnicode` destination the reader accepts. `blocks` and `search` give every code shown text, U+FFFD where it has none, and do not read `ActualText`, so these glyphs could not read back as drawn; refusing the text would fail calls that worked before shaping existed. The price is that such text looks other than the font's designer meant.
