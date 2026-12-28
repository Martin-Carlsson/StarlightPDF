//! Preparing a password: `SASLprep` (RFC 4013), a profile of RFC 3454, whose tables of Unicode 3.2 are here by name.

#[cfg(test)]
mod tests;

use crate::bidi_class::{Class, backward, class};
use crate::normalize::nfkc;

/// Table A.1, as sorted ranges.
static UNASSIGNED: [(char, char); 396] = [
    ('\u{221}', '\u{221}'),
    ('\u{234}', '\u{24f}'),
    ('\u{2ae}', '\u{2af}'),
    ('\u{2ef}', '\u{2ff}'),
    ('\u{350}', '\u{35f}'),
    ('\u{370}', '\u{373}'),
    ('\u{376}', '\u{379}'),
    ('\u{37b}', '\u{37d}'),
    ('\u{37f}', '\u{383}'),
    ('\u{38b}', '\u{38b}'),
    ('\u{38d}', '\u{38d}'),
    ('\u{3a2}', '\u{3a2}'),
    ('\u{3cf}', '\u{3cf}'),
    ('\u{3f7}', '\u{3ff}'),
    ('\u{487}', '\u{487}'),
    ('\u{4cf}', '\u{4cf}'),
    ('\u{4f6}', '\u{4f7}'),
    ('\u{4fa}', '\u{4ff}'),
    ('\u{510}', '\u{530}'),
    ('\u{557}', '\u{558}'),
    ('\u{560}', '\u{560}'),
    ('\u{588}', '\u{588}'),
    ('\u{58b}', '\u{590}'),
    ('\u{5a2}', '\u{5a2}'),
    ('\u{5ba}', '\u{5ba}'),
    ('\u{5c5}', '\u{5cf}'),
    ('\u{5eb}', '\u{5ef}'),
    ('\u{5f5}', '\u{60b}'),
    ('\u{60d}', '\u{61a}'),
    ('\u{61c}', '\u{61e}'),
    ('\u{620}', '\u{620}'),
    ('\u{63b}', '\u{63f}'),
    ('\u{656}', '\u{65f}'),
    ('\u{6ee}', '\u{6ef}'),
    ('\u{6ff}', '\u{6ff}'),
    ('\u{70e}', '\u{70e}'),
    ('\u{72d}', '\u{72f}'),
    ('\u{74b}', '\u{77f}'),
    ('\u{7b2}', '\u{900}'),
    ('\u{904}', '\u{904}'),
    ('\u{93a}', '\u{93b}'),
    ('\u{94e}', '\u{94f}'),
    ('\u{955}', '\u{957}'),
    ('\u{971}', '\u{980}'),
    ('\u{984}', '\u{984}'),
    ('\u{98d}', '\u{98e}'),
    ('\u{991}', '\u{992}'),
    ('\u{9a9}', '\u{9a9}'),
    ('\u{9b1}', '\u{9b1}'),
    ('\u{9b3}', '\u{9b5}'),
    ('\u{9ba}', '\u{9bb}'),
    ('\u{9bd}', '\u{9bd}'),
    ('\u{9c5}', '\u{9c6}'),
    ('\u{9c9}', '\u{9ca}'),
    ('\u{9ce}', '\u{9d6}'),
    ('\u{9d8}', '\u{9db}'),
    ('\u{9de}', '\u{9de}'),
    ('\u{9e4}', '\u{9e5}'),
    ('\u{9fb}', '\u{a01}'),
    ('\u{a03}', '\u{a04}'),
    ('\u{a0b}', '\u{a0e}'),
    ('\u{a11}', '\u{a12}'),
    ('\u{a29}', '\u{a29}'),
    ('\u{a31}', '\u{a31}'),
    ('\u{a34}', '\u{a34}'),
    ('\u{a37}', '\u{a37}'),
    ('\u{a3a}', '\u{a3b}'),
    ('\u{a3d}', '\u{a3d}'),
    ('\u{a43}', '\u{a46}'),
    ('\u{a49}', '\u{a4a}'),
    ('\u{a4e}', '\u{a58}'),
    ('\u{a5d}', '\u{a5d}'),
    ('\u{a5f}', '\u{a65}'),
    ('\u{a75}', '\u{a80}'),
    ('\u{a84}', '\u{a84}'),
    ('\u{a8c}', '\u{a8c}'),
    ('\u{a8e}', '\u{a8e}'),
    ('\u{a92}', '\u{a92}'),
    ('\u{aa9}', '\u{aa9}'),
    ('\u{ab1}', '\u{ab1}'),
    ('\u{ab4}', '\u{ab4}'),
    ('\u{aba}', '\u{abb}'),
    ('\u{ac6}', '\u{ac6}'),
    ('\u{aca}', '\u{aca}'),
    ('\u{ace}', '\u{acf}'),
    ('\u{ad1}', '\u{adf}'),
    ('\u{ae1}', '\u{ae5}'),
    ('\u{af0}', '\u{b00}'),
    ('\u{b04}', '\u{b04}'),
    ('\u{b0d}', '\u{b0e}'),
    ('\u{b11}', '\u{b12}'),
    ('\u{b29}', '\u{b29}'),
    ('\u{b31}', '\u{b31}'),
    ('\u{b34}', '\u{b35}'),
    ('\u{b3a}', '\u{b3b}'),
    ('\u{b44}', '\u{b46}'),
    ('\u{b49}', '\u{b4a}'),
    ('\u{b4e}', '\u{b55}'),
    ('\u{b58}', '\u{b5b}'),
    ('\u{b5e}', '\u{b5e}'),
    ('\u{b62}', '\u{b65}'),
    ('\u{b71}', '\u{b81}'),
    ('\u{b84}', '\u{b84}'),
    ('\u{b8b}', '\u{b8d}'),
    ('\u{b91}', '\u{b91}'),
    ('\u{b96}', '\u{b98}'),
    ('\u{b9b}', '\u{b9b}'),
    ('\u{b9d}', '\u{b9d}'),
    ('\u{ba0}', '\u{ba2}'),
    ('\u{ba5}', '\u{ba7}'),
    ('\u{bab}', '\u{bad}'),
    ('\u{bb6}', '\u{bb6}'),
    ('\u{bba}', '\u{bbd}'),
    ('\u{bc3}', '\u{bc5}'),
    ('\u{bc9}', '\u{bc9}'),
    ('\u{bce}', '\u{bd6}'),
    ('\u{bd8}', '\u{be6}'),
    ('\u{bf3}', '\u{c00}'),
    ('\u{c04}', '\u{c04}'),
    ('\u{c0d}', '\u{c0d}'),
    ('\u{c11}', '\u{c11}'),
    ('\u{c29}', '\u{c29}'),
    ('\u{c34}', '\u{c34}'),
    ('\u{c3a}', '\u{c3d}'),
    ('\u{c45}', '\u{c45}'),
    ('\u{c49}', '\u{c49}'),
    ('\u{c4e}', '\u{c54}'),
    ('\u{c57}', '\u{c5f}'),
    ('\u{c62}', '\u{c65}'),
    ('\u{c70}', '\u{c81}'),
    ('\u{c84}', '\u{c84}'),
    ('\u{c8d}', '\u{c8d}'),
    ('\u{c91}', '\u{c91}'),
    ('\u{ca9}', '\u{ca9}'),
    ('\u{cb4}', '\u{cb4}'),
    ('\u{cba}', '\u{cbd}'),
    ('\u{cc5}', '\u{cc5}'),
    ('\u{cc9}', '\u{cc9}'),
    ('\u{cce}', '\u{cd4}'),
    ('\u{cd7}', '\u{cdd}'),
    ('\u{cdf}', '\u{cdf}'),
    ('\u{ce2}', '\u{ce5}'),
    ('\u{cf0}', '\u{d01}'),
    ('\u{d04}', '\u{d04}'),
    ('\u{d0d}', '\u{d0d}'),
    ('\u{d11}', '\u{d11}'),
    ('\u{d29}', '\u{d29}'),
    ('\u{d3a}', '\u{d3d}'),
    ('\u{d44}', '\u{d45}'),
    ('\u{d49}', '\u{d49}'),
    ('\u{d4e}', '\u{d56}'),
    ('\u{d58}', '\u{d5f}'),
    ('\u{d62}', '\u{d65}'),
    ('\u{d70}', '\u{d81}'),
    ('\u{d84}', '\u{d84}'),
    ('\u{d97}', '\u{d99}'),
    ('\u{db2}', '\u{db2}'),
    ('\u{dbc}', '\u{dbc}'),
    ('\u{dbe}', '\u{dbf}'),
    ('\u{dc7}', '\u{dc9}'),
    ('\u{dcb}', '\u{dce}'),
    ('\u{dd5}', '\u{dd5}'),
    ('\u{dd7}', '\u{dd7}'),
    ('\u{de0}', '\u{df1}'),
    ('\u{df5}', '\u{e00}'),
    ('\u{e3b}', '\u{e3e}'),
    ('\u{e5c}', '\u{e80}'),
    ('\u{e83}', '\u{e83}'),
    ('\u{e85}', '\u{e86}'),
    ('\u{e89}', '\u{e89}'),
    ('\u{e8b}', '\u{e8c}'),
    ('\u{e8e}', '\u{e93}'),
    ('\u{e98}', '\u{e98}'),
    ('\u{ea0}', '\u{ea0}'),
    ('\u{ea4}', '\u{ea4}'),
    ('\u{ea6}', '\u{ea6}'),
    ('\u{ea8}', '\u{ea9}'),
    ('\u{eac}', '\u{eac}'),
    ('\u{eba}', '\u{eba}'),
    ('\u{ebe}', '\u{ebf}'),
    ('\u{ec5}', '\u{ec5}'),
    ('\u{ec7}', '\u{ec7}'),
    ('\u{ece}', '\u{ecf}'),
    ('\u{eda}', '\u{edb}'),
    ('\u{ede}', '\u{eff}'),
    ('\u{f48}', '\u{f48}'),
    ('\u{f6b}', '\u{f70}'),
    ('\u{f8c}', '\u{f8f}'),
    ('\u{f98}', '\u{f98}'),
    ('\u{fbd}', '\u{fbd}'),
    ('\u{fcd}', '\u{fce}'),
    ('\u{fd0}', '\u{fff}'),
    ('\u{1022}', '\u{1022}'),
    ('\u{1028}', '\u{1028}'),
    ('\u{102b}', '\u{102b}'),
    ('\u{1033}', '\u{1035}'),
    ('\u{103a}', '\u{103f}'),
    ('\u{105a}', '\u{109f}'),
    ('\u{10c6}', '\u{10cf}'),
    ('\u{10f9}', '\u{10fa}'),
    ('\u{10fc}', '\u{10ff}'),
    ('\u{115a}', '\u{115e}'),
    ('\u{11a3}', '\u{11a7}'),
    ('\u{11fa}', '\u{11ff}'),
    ('\u{1207}', '\u{1207}'),
    ('\u{1247}', '\u{1247}'),
    ('\u{1249}', '\u{1249}'),
    ('\u{124e}', '\u{124f}'),
    ('\u{1257}', '\u{1257}'),
    ('\u{1259}', '\u{1259}'),
    ('\u{125e}', '\u{125f}'),
    ('\u{1287}', '\u{1287}'),
    ('\u{1289}', '\u{1289}'),
    ('\u{128e}', '\u{128f}'),
    ('\u{12af}', '\u{12af}'),
    ('\u{12b1}', '\u{12b1}'),
    ('\u{12b6}', '\u{12b7}'),
    ('\u{12bf}', '\u{12bf}'),
    ('\u{12c1}', '\u{12c1}'),
    ('\u{12c6}', '\u{12c7}'),
    ('\u{12cf}', '\u{12cf}'),
    ('\u{12d7}', '\u{12d7}'),
    ('\u{12ef}', '\u{12ef}'),
    ('\u{130f}', '\u{130f}'),
    ('\u{1311}', '\u{1311}'),
    ('\u{1316}', '\u{1317}'),
    ('\u{131f}', '\u{131f}'),
    ('\u{1347}', '\u{1347}'),
    ('\u{135b}', '\u{1360}'),
    ('\u{137d}', '\u{139f}'),
    ('\u{13f5}', '\u{1400}'),
    ('\u{1677}', '\u{167f}'),
    ('\u{169d}', '\u{169f}'),
    ('\u{16f1}', '\u{16ff}'),
    ('\u{170d}', '\u{170d}'),
    ('\u{1715}', '\u{171f}'),
    ('\u{1737}', '\u{173f}'),
    ('\u{1754}', '\u{175f}'),
    ('\u{176d}', '\u{176d}'),
    ('\u{1771}', '\u{1771}'),
    ('\u{1774}', '\u{177f}'),
    ('\u{17dd}', '\u{17df}'),
    ('\u{17ea}', '\u{17ff}'),
    ('\u{180f}', '\u{180f}'),
    ('\u{181a}', '\u{181f}'),
    ('\u{1878}', '\u{187f}'),
    ('\u{18aa}', '\u{1dff}'),
    ('\u{1e9c}', '\u{1e9f}'),
    ('\u{1efa}', '\u{1eff}'),
    ('\u{1f16}', '\u{1f17}'),
    ('\u{1f1e}', '\u{1f1f}'),
    ('\u{1f46}', '\u{1f47}'),
    ('\u{1f4e}', '\u{1f4f}'),
    ('\u{1f58}', '\u{1f58}'),
    ('\u{1f5a}', '\u{1f5a}'),
    ('\u{1f5c}', '\u{1f5c}'),
    ('\u{1f5e}', '\u{1f5e}'),
    ('\u{1f7e}', '\u{1f7f}'),
    ('\u{1fb5}', '\u{1fb5}'),
    ('\u{1fc5}', '\u{1fc5}'),
    ('\u{1fd4}', '\u{1fd5}'),
    ('\u{1fdc}', '\u{1fdc}'),
    ('\u{1ff0}', '\u{1ff1}'),
    ('\u{1ff5}', '\u{1ff5}'),
    ('\u{1fff}', '\u{1fff}'),
    ('\u{2053}', '\u{2056}'),
    ('\u{2058}', '\u{205e}'),
    ('\u{2064}', '\u{2069}'),
    ('\u{2072}', '\u{2073}'),
    ('\u{208f}', '\u{209f}'),
    ('\u{20b2}', '\u{20cf}'),
    ('\u{20eb}', '\u{20ff}'),
    ('\u{213b}', '\u{213c}'),
    ('\u{214c}', '\u{2152}'),
    ('\u{2184}', '\u{218f}'),
    ('\u{23cf}', '\u{23ff}'),
    ('\u{2427}', '\u{243f}'),
    ('\u{244b}', '\u{245f}'),
    ('\u{24ff}', '\u{24ff}'),
    ('\u{2614}', '\u{2615}'),
    ('\u{2618}', '\u{2618}'),
    ('\u{267e}', '\u{267f}'),
    ('\u{268a}', '\u{2700}'),
    ('\u{2705}', '\u{2705}'),
    ('\u{270a}', '\u{270b}'),
    ('\u{2728}', '\u{2728}'),
    ('\u{274c}', '\u{274c}'),
    ('\u{274e}', '\u{274e}'),
    ('\u{2753}', '\u{2755}'),
    ('\u{2757}', '\u{2757}'),
    ('\u{275f}', '\u{2760}'),
    ('\u{2795}', '\u{2797}'),
    ('\u{27b0}', '\u{27b0}'),
    ('\u{27bf}', '\u{27cf}'),
    ('\u{27ec}', '\u{27ef}'),
    ('\u{2b00}', '\u{2e7f}'),
    ('\u{2e9a}', '\u{2e9a}'),
    ('\u{2ef4}', '\u{2eff}'),
    ('\u{2fd6}', '\u{2fef}'),
    ('\u{2ffc}', '\u{2fff}'),
    ('\u{3040}', '\u{3040}'),
    ('\u{3097}', '\u{3098}'),
    ('\u{3100}', '\u{3104}'),
    ('\u{312d}', '\u{3130}'),
    ('\u{318f}', '\u{318f}'),
    ('\u{31b8}', '\u{31ef}'),
    ('\u{321d}', '\u{321f}'),
    ('\u{3244}', '\u{3250}'),
    ('\u{327c}', '\u{327e}'),
    ('\u{32cc}', '\u{32cf}'),
    ('\u{32ff}', '\u{32ff}'),
    ('\u{3377}', '\u{337a}'),
    ('\u{33de}', '\u{33df}'),
    ('\u{33ff}', '\u{33ff}'),
    ('\u{4db6}', '\u{4dff}'),
    ('\u{9fa6}', '\u{9fff}'),
    ('\u{a48d}', '\u{a48f}'),
    ('\u{a4c7}', '\u{abff}'),
    ('\u{d7a4}', '\u{d7ff}'),
    ('\u{fa2e}', '\u{fa2f}'),
    ('\u{fa6b}', '\u{faff}'),
    ('\u{fb07}', '\u{fb12}'),
    ('\u{fb18}', '\u{fb1c}'),
    ('\u{fb37}', '\u{fb37}'),
    ('\u{fb3d}', '\u{fb3d}'),
    ('\u{fb3f}', '\u{fb3f}'),
    ('\u{fb42}', '\u{fb42}'),
    ('\u{fb45}', '\u{fb45}'),
    ('\u{fbb2}', '\u{fbd2}'),
    ('\u{fd40}', '\u{fd4f}'),
    ('\u{fd90}', '\u{fd91}'),
    ('\u{fdc8}', '\u{fdcf}'),
    ('\u{fdfd}', '\u{fdff}'),
    ('\u{fe10}', '\u{fe1f}'),
    ('\u{fe24}', '\u{fe2f}'),
    ('\u{fe47}', '\u{fe48}'),
    ('\u{fe53}', '\u{fe53}'),
    ('\u{fe67}', '\u{fe67}'),
    ('\u{fe6c}', '\u{fe6f}'),
    ('\u{fe75}', '\u{fe75}'),
    ('\u{fefd}', '\u{fefe}'),
    ('\u{ff00}', '\u{ff00}'),
    ('\u{ffbf}', '\u{ffc1}'),
    ('\u{ffc8}', '\u{ffc9}'),
    ('\u{ffd0}', '\u{ffd1}'),
    ('\u{ffd8}', '\u{ffd9}'),
    ('\u{ffdd}', '\u{ffdf}'),
    ('\u{ffe7}', '\u{ffe7}'),
    ('\u{ffef}', '\u{fff8}'),
    ('\u{10000}', '\u{102ff}'),
    ('\u{1031f}', '\u{1031f}'),
    ('\u{10324}', '\u{1032f}'),
    ('\u{1034b}', '\u{103ff}'),
    ('\u{10426}', '\u{10427}'),
    ('\u{1044e}', '\u{1cfff}'),
    ('\u{1d0f6}', '\u{1d0ff}'),
    ('\u{1d127}', '\u{1d129}'),
    ('\u{1d1de}', '\u{1d3ff}'),
    ('\u{1d455}', '\u{1d455}'),
    ('\u{1d49d}', '\u{1d49d}'),
    ('\u{1d4a0}', '\u{1d4a1}'),
    ('\u{1d4a3}', '\u{1d4a4}'),
    ('\u{1d4a7}', '\u{1d4a8}'),
    ('\u{1d4ad}', '\u{1d4ad}'),
    ('\u{1d4ba}', '\u{1d4ba}'),
    ('\u{1d4bc}', '\u{1d4bc}'),
    ('\u{1d4c1}', '\u{1d4c1}'),
    ('\u{1d4c4}', '\u{1d4c4}'),
    ('\u{1d506}', '\u{1d506}'),
    ('\u{1d50b}', '\u{1d50c}'),
    ('\u{1d515}', '\u{1d515}'),
    ('\u{1d51d}', '\u{1d51d}'),
    ('\u{1d53a}', '\u{1d53a}'),
    ('\u{1d53f}', '\u{1d53f}'),
    ('\u{1d545}', '\u{1d545}'),
    ('\u{1d547}', '\u{1d549}'),
    ('\u{1d551}', '\u{1d551}'),
    ('\u{1d6a4}', '\u{1d6a7}'),
    ('\u{1d7ca}', '\u{1d7cd}'),
    ('\u{1d800}', '\u{1fffd}'),
    ('\u{2a6d7}', '\u{2f7ff}'),
    ('\u{2fa1e}', '\u{2fffd}'),
    ('\u{30000}', '\u{3fffd}'),
    ('\u{40000}', '\u{4fffd}'),
    ('\u{50000}', '\u{5fffd}'),
    ('\u{60000}', '\u{6fffd}'),
    ('\u{70000}', '\u{7fffd}'),
    ('\u{80000}', '\u{8fffd}'),
    ('\u{90000}', '\u{9fffd}'),
    ('\u{a0000}', '\u{afffd}'),
    ('\u{b0000}', '\u{bfffd}'),
    ('\u{c0000}', '\u{cfffd}'),
    ('\u{d0000}', '\u{dfffd}'),
    ('\u{e0000}', '\u{e0000}'),
    ('\u{e0002}', '\u{e001f}'),
    ('\u{e0080}', '\u{efffd}'),
];

/// Table A.1: unassigned code points.
pub(super) fn a_1(character: char) -> bool {
    let after = UNASSIGNED.partition_point(|&(first, _)| first <= character);
    let range = after.checked_sub(1).and_then(|at| UNASSIGNED.get(at));
    range.is_some_and(|&(_, last)| character <= last)
}

/// Table B.1: commonly mapped to nothing.
const fn b_1(character: char) -> bool {
    matches!(
        character,
        '\u{ad}'
            | '\u{34f}'
            | '\u{1806}'
            | '\u{180b}'..='\u{180d}'
            | '\u{200b}'..='\u{200d}'
            | '\u{2060}'
            | '\u{fe00}'..='\u{fe0f}'
            | '\u{feff}'
    )
}

/// Table C.1.2: non-ASCII space characters.
const fn c_1_2(character: char) -> bool {
    matches!(
        character,
        '\u{a0}' | '\u{1680}' | '\u{2000}'..='\u{200b}' | '\u{202f}' | '\u{205f}' | '\u{3000}'
    )
}

/// Table C.2.1: ASCII control characters.
const fn c_2_1(character: char) -> bool {
    matches!(character, '\0'..='\u{1f}' | '\u{7f}')
}

/// Table C.2.2: non-ASCII control characters.
const fn c_2_2(character: char) -> bool {
    matches!(
        character,
        '\u{80}'..='\u{9f}'
            | '\u{6dd}'
            | '\u{70f}'
            | '\u{180e}'
            | '\u{200c}'..='\u{200d}'
            | '\u{2028}'..='\u{2029}'
            | '\u{2060}'..='\u{2063}'
            | '\u{206a}'..='\u{206f}'
            | '\u{feff}'
            | '\u{fff9}'..='\u{fffc}'
            | '\u{1d173}'..='\u{1d17a}'
    )
}

/// Table C.3: private use.
const fn c_3(character: char) -> bool {
    matches!(
        character,
        '\u{e000}'..='\u{f8ff}' | '\u{f0000}'..='\u{ffffd}' | '\u{100000}'..='\u{10fffd}'
    )
}

/// Table C.4: non-character code points, each plane's last two among them.
fn c_4(character: char) -> bool {
    matches!(character, '\u{fdd0}'..='\u{fdef}') || u32::from(character) & 0xfffe == 0xfffe
}

/// Table C.6: inappropriate for plain text.
const fn c_6(character: char) -> bool {
    matches!(character, '\u{fff9}'..='\u{fffd}')
}

/// Table C.7: inappropriate for canonical representation.
const fn c_7(character: char) -> bool {
    matches!(character, '\u{2ff0}'..='\u{2ffb}')
}

/// Table C.8: change display properties or are deprecated.
const fn c_8(character: char) -> bool {
    matches!(
        character,
        '\u{340}'..='\u{341}'
            | '\u{200e}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{206a}'..='\u{206f}'
    )
}

/// Table C.9: tagging characters.
const fn c_9(character: char) -> bool {
    matches!(character, '\u{e0001}' | '\u{e0020}'..='\u{e007f}')
}

/// `password` prepared as a query, its unassigned code points kept (RFC 4013, 2; RFC 3454, 6 and 7); none where
/// the output is prohibited or its bidirectional text is.
///
/// Normalization and bidirectional classes are of Unicode 16.0, not 3.2.
pub(super) fn query(password: &str) -> Option<String> {
    let mapped: String = password
        .chars()
        .map(|character| if c_1_2(character) { ' ' } else { character })
        .filter(|&character| !b_1(character))
        .collect();
    let prepared = nfkc(&mapped);
    // Table C.5 lists surrogates, which no `char` is.
    let prohibited = |character: char| {
        [c_1_2, c_2_1, c_2_2, c_3, c_4, c_6, c_7, c_8, c_9]
            .iter()
            .any(|lists| lists(character))
    };
    let leftward = |character: char| backward(class(character));
    let right_to_left = prepared.contains(leftward)
        && (prepared.contains(|character: char| class(character) == Class::LeftToRight)
            || !prepared.starts_with(leftward)
            || !prepared.ends_with(leftward));
    (!prepared.contains(prohibited) && !right_to_left).then_some(prepared)
}
