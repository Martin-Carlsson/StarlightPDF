// Reads the LZW streams a save writes, in Node.js or a browser, sharing no code with the library: only `EarlyChange`
// 1 (ISO 32000-2:2020, 7.4.4.2), which the writer makes.
import { byte, need } from "./decode.mjs";

/**
 * The `LZWDecode` data `data` of `EarlyChange` 1, decoded: codes of 9 to 12 bits, 256 clearing the table, 257 ending
 * the data (ISO 32000-2:2020, 7.4.4.2).
 * @type {(data: Uint8Array) => Uint8Array}
 */
export function unlzw(data) {
  /** The entries from 258. @type {number[][]} */
  let table = [];
  /** @type {number[] | undefined} */
  let before;
  /** @type {number[]} */
  const out = [];
  let at = 0;
  for (;;) {
    // One code early, as the decoder makes each entry a code after the encoder.
    const width = Math.min(12, Math.max(9, (258 + table.length + 1).toString(2).length));
    need(at + width <= data.length * 8, "LZW data without EOD");
    let code = 0;
    for (let step = 0; step < width; step += 1) {
      code = code * 2 + ((byte(data, at >> 3) >> (7 - (at & 7))) & 1);
      at += 1;
    }
    if (code === 256) {
      [table, before] = [[], undefined];
      continue;
    }
    if (code === 257) {
      return Uint8Array.from(out);
    }
    const repeated = code === 258 + table.length && before !== undefined ? [...before, before[0] ?? 0] : undefined;
    const string = (code < 256 ? [code] : table[code - 258]) ?? repeated;
    need(string !== undefined, "an LZW code past the table");
    if (before !== undefined && 258 + table.length < 4096) {
      table.push([...before, string[0] ?? 0]);
    }
    out.push(...string);
    before = string;
  }
}
