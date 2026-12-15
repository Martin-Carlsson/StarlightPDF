// Checks a font program's sfnt checksums (ISO/IEC 14496-22, 5.2).

/** The sum of `data` as big-endian 32-bit words, zero-padded to a multiple of 4 bytes. @type {(data: Uint8Array) => number} */
function wordSum(data) {
  let total = 0;
  for (let at = 0; at < data.length; at += 4) {
    const word = [0, 1, 2, 3].reduce((value, place) => value * 256 + (data[at + place] ?? 0), 0);
    total = (total + word) % 0x100000000;
  }
  return total;
}

/**
 * Whether the checksums of the sfnt `font` balance (ISO/IEC 14496-22, the table directory and head): `balanced` when
 * each table's recorded checksum is its data's, head's counted with checkSumAdjustment 0, and the whole font adds to
 * 0xB1B0AFBA; else `unbalanced` and the tags that do not, `whole` for the font; `malformed` where the directory does
 * not fit.
 * @type {(font: Uint8Array) => string}
 */
export function sfntChecksums(font) {
  const view = new DataView(font.buffer, font.byteOffset, font.byteLength);
  /** @type {string[]} */
  const wrong = [];
  let head = false;
  try {
    for (let index = 0, count = view.getUint16(4); index < count; index++) {
      const record = 12 + 16 * index;
      const [recorded, offset, length] = [
        view.getUint32(record + 4),
        view.getUint32(record + 8),
        view.getUint32(record + 12),
      ];
      const tag = String.fromCharCode(...font.subarray(record, record + 4));
      const data = font.slice(offset, offset + length);
      if (data.length !== length) {
        throw new RangeError("a table past the end");
      }
      if (tag === "head") {
        head = true;
        new DataView(data.buffer).setUint32(8, 0);
      }
      if (wordSum(data) !== recorded) {
        wrong.push(tag);
      }
    }
  } catch (error) {
    if (error instanceof RangeError) {
      return "malformed";
    }
    throw error;
  }
  if (!head || wordSum(font) !== 0xb1b0afba) {
    wrong.push("whole");
  }
  return wrong.length === 0 ? "balanced" : `unbalanced ${wrong.join(" ")}`;
}
