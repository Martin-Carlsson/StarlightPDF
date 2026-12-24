// Reads a saved file, for `read=layout`, `read=size` and `read=update`, and checks a save without rendering.
import { inflate } from "./decode.mjs";
import { digest, entry, filters, find, latin1, names, parseObject, save, snapshot, tokens, white } from "../runner.mjs";

/**
 * @import { Obj } from "../runner.mjs"
 * @import { Api, Document } from "../api.mts"
 */

/** The expected value of a save no larger than one with the same options but `color_space`. */
const PLAIN = "no-larger-than-plain";

/** Whether the module lacks rendering and `given` save options need it: subsetting fonts, or changing images or colours. @type {(api: Api, given: Map<string, string>) => Promise<boolean>} */
export async function needsRendering(api, given) {
  const needs =
    names(given.get("optimizations")).includes("SubsetFonts") ||
    ["color_space", "image_quality", "image_resolution"].some((key) => given.has(key));
  return needs && !(await api.capabilities()).includes("Rendering");
}

/**
 * A save with `given` options, which need rendering, in a module without it: `expected` when it fails
 * `CapabilityMissing` and leaves `document` as before, the code when it fails otherwise.
 * @type {(api: Api, document: Document, given: Map<string, string>, expected: string) => Promise<string>}
 */
export async function withoutRendering(api, document, given, expected) {
  // One that no signature or encryption of the source stops, as neither comes before `CapabilityMissing`.
  const plain = new Map([
    ["break_signatures", ""],
    ["cipher", "Unencrypted"],
  ]);
  const before = await snapshot(api, document, plain);
  try {
    await save(document, await api.Sink.inMemory(), given);
  } catch (error) {
    if (!(error instanceof api.PdfError)) {
      throw error;
    }
    if (error.code !== "CapabilityMissing") {
      return error.code;
    }
    const after = await snapshot(api, document, plain);
    if (after.length !== before.length || after.some((byte, at) => byte !== before[at])) {
      throw new Error("CapabilityMissing with the document changed");
    }
    return expected;
  }
  throw new Error("saved without rendering");
}

/** How many bytes a save with `given` options writes; fails unless its report counts them. @type {(api: Api, document: Document, given: Map<string, string>) => Promise<number>} */
async function written(api, document, given) {
  const sink = await api.Sink.inMemory();
  const report = await save(document, sink, given);
  const saved = await sink.takeBytes();
  await digest(document, given, saved);
  const count = saved.length;
  if (report.length !== count) {
    throw new Error(`a report of ${report.length} bytes for ${count} written`);
  }
  return count;
}

/**
 * `no-larger` when a save with `given` options writes no more bytes than one with the defaults, else
 * `larger by N`; where `expected` is `no-larger-than-plain`, that when it writes no more than one with `given` but
 * `color_space`, else `larger than plain by N`.
 * @type {(api: Api, document: Document, given: Map<string, string>, expected: string) => Promise<string>}
 */
export async function size(api, document, given, expected) {
  if (expected === PLAIN) {
    const plain = new Map([...given].filter(([key]) => key !== "color_space"));
    const more = (await written(api, document, given)) - (await written(api, document, plain));
    return more > 0 ? `larger than plain by ${more}` : PLAIN;
  }
  const more = (await written(api, document, given)) - (await written(api, document, new Map()));
  return more > 0 ? `larger by ${more}` : "no-larger";
}

/** Whether `byte` is a decimal digit. @type {(byte: number | undefined) => boolean} */
function digit(byte) {
  return byte !== undefined && byte >= 0x30 && byte <= 0x39;
}

/** Where the next `N G obj` at or after `from` starts, and where its body starts after `obj` (ISO 32000-2:2020, 7.3.10). @type {(saved: Uint8Array, from: number) => [number, number] | undefined} */
function header(saved, from) {
  for (let search = from; ;) {
    const at = find(saved, latin1("obj"), search);
    if (at < 0) {
      return undefined;
    }
    search = at + "obj".length;
    const after = saved[search];
    if (after !== undefined && !white(after) && !"<[(/".includes(String.fromCharCode(after))) {
      continue;
    }
    /** The index after the run of bytes before `end` that `kind` holds. @type {(end: number, kind: (byte: number | undefined) => boolean) => number} */
    const back = (end, kind) => {
      let start = end;
      while (start > 0 && kind(saved[start - 1])) {
        start -= 1;
      }
      return start;
    };
    const generation = back(at, (byte) => white(byte, true));
    const spaced = back(generation, digit);
    const number = back(spaced, (byte) => white(byte, true));
    const start = back(number, digit);
    if (spaced < generation && number < spaced && start < number && (start === 0 || white(saved[start - 1]))) {
      return [start, search];
    }
  }
}

/**
 * The object whose body starts at `body`, after its `obj`, and where the bytes after its `endobj` start; a stream's data
 * ends where its direct `Length` says (ISO 32000-2:2020, 7.3.8.1, 7.3.10).
 * @type {(saved: Uint8Array, body: number) => [number, { data: Uint8Array | undefined, value: Obj }]}
 */
function topObject(saved, body) {
  const where = `an object at ${body}`;
  const end = find(saved, latin1("endobj"), body);
  if (end < 0) {
    throw new Error(`${where}: no endobj`);
  }
  const keyword = find(saved, latin1("stream"), body);
  /** @type {(until: number) => Obj} */
  const parsed = (until) => parseObject(tokens(new TextDecoder("latin1").decode(saved.subarray(body, until))), 0)[0];
  if (keyword < 0 || keyword >= end) {
    return [end + "endobj".length, { data: undefined, value: parsed(end) }];
  }
  const value = parsed(keyword);
  const after = keyword + "stream".length;
  const eol = saved[after] === 13 && saved[after + 1] === 10 ? 2 : saved[after] === 10 ? 1 : 0;
  const length = entry(value, "Length");
  if (eol === 0 || length === undefined || !("other" in length) || !/^\d+$/u.test(length.other)) {
    throw new Error(`${where}: no end of line after stream, or no direct Length`);
  }
  const begin = after + eol;
  const stop = begin + Number(length.other);
  let rest = stop;
  while (white(saved[rest])) {
    rest += 1;
  }
  if (stop > saved.length || find(saved.subarray(rest, rest + "endstream".length), latin1("endstream"), 0) !== 0) {
    throw new Error(`${where}: no endstream where Length ends`);
  }
  const close = find(saved, latin1("endobj"), stop);
  if (close < 0) {
    throw new Error(`${where}: no endobj`);
  }
  return [close + "endobj".length, { data: saved.subarray(begin, stop), value }];
}

/** The objects the object stream `top` holds: its `N`, once its data, inflated by the runner, starts with `N` pairs of numbers before `First` (ISO 32000-2:2020, 7.5.7). @type {(top: { data: Uint8Array | undefined, value: Obj }) => number} */
function members(top) {
  /** @type {(key: string) => number | undefined} */
  const whole = (key) => {
    const found = entry(top.value, key);
    return found !== undefined && "other" in found && /^\d+$/u.test(found.other) ? Number(found.other) : undefined;
  };
  const [count, first] = [whole("N"), whole("First")];
  if (count === undefined || first === undefined) {
    throw new Error("an object stream without a direct N and First");
  }
  if (entry(top.value, "DecodeParms") !== undefined) {
    throw new Error("an object stream with DecodeParms");
  }
  const stored = top.data ?? new Uint8Array();
  const filter = filters(entry(top.value, "Filter"));
  if (filter !== "none" && filter !== "FlateDecode") {
    throw new Error(`an object stream filtered by ${filter}`);
  }
  const data = filter === "none" ? stored : inflate([stored]);
  if (first > data.length) {
    throw new Error("an object stream shorter than First");
  }
  const pairs = tokens(new TextDecoder("latin1").decode(data.subarray(0, first)));
  if (pairs.length !== 2 * count || !pairs.every((word) => /^\d+$/u.test(word))) {
    throw new Error("an object stream whose pairs before First are not N");
  }
  return count;
}

/** `table` or `stream`: what the cross-reference section `startxref` names is (ISO 32000-2:2020, 7.5.4, 7.5.5, 7.5.8). @type {(saved: Uint8Array) => string} */
function crossReference(saved) {
  const bad = "no cross-reference section at startxref";
  const offset = startxref(saved);
  if (offset === undefined || offset > saved.length) {
    throw new Error(bad);
  }
  if (new TextDecoder("latin1").decode(saved.subarray(offset, offset + 4)) === "xref") {
    return "table";
  }
  const found = header(saved, offset);
  if (found === undefined || found[0] !== offset) {
    throw new Error(bad);
  }
  const { data, value } = topObject(saved, found[1])[1];
  const kind = entry(value, "Type");
  if (kind === undefined || !("name" in kind) || kind.name !== "XRef" || data === undefined) {
    throw new Error(bad);
  }
  return "stream";
}

/** `top=K packed=M xref=table|stream`: the objects `saved` holds at its top level, those its object streams hold, inflated by the runner, and the kind of its last cross-reference section (ISO 32000-2:2020, 7.5.7, 7.5.8). @type {(saved: Uint8Array) => string} */
export function layout(saved) {
  const objects = [];
  for (let found = header(saved, 0); found !== undefined;) {
    const [next, top] = topObject(saved, found[1]);
    objects.push(top);
    found = header(saved, next);
  }
  let packed = 0;
  for (const top of objects) {
    const kind = entry(top.value, "Type");
    if (kind !== undefined && "name" in kind && kind.name === "ObjStm") {
      packed += members(top);
    }
  }
  return `top=${objects.length} packed=${packed} xref=${crossReference(saved)}`;
}

/** The offset the last `startxref` of `bytes` gives (ISO 32000-2:2020, 7.5.5). @type {(bytes: Uint8Array) => number | undefined} */
function startxref(bytes) {
  const text = new TextDecoder("latin1").decode(bytes);
  const at = text.lastIndexOf("startxref");
  const digits = /^[\0\t\n\f\r ]*([0-9]+)/u.exec(text.slice(at + "startxref".length));
  return at < 0 || digits?.[1] === undefined ? undefined : Number(digits[1]);
}

/** The numbers of the type 0 rows of the cross-reference stream `top`, by its `W` and `Index`, its data inflated by the runner (ISO 32000-2:2020, 7.5.8). @type {(top: { data: Uint8Array | undefined, value: Obj }) => number[]} */
function streamFree(top) {
  const kind = entry(top.value, "Type");
  if (kind === undefined || !("name" in kind) || kind.name !== "XRef") {
    throw new Error("a cross-reference stream not of Type XRef");
  }
  /** @type {(key: string) => number[] | undefined} */
  const whole = (key) => {
    const found = entry(top.value, key);
    if (found === undefined || !("array" in found)) {
      return undefined;
    }
    const items = found.array.map((item) => ("other" in item && /^\d+$/u.test(item.other) ? Number(item.other) : -1));
    return items.includes(-1) ? undefined : items;
  };
  const widths = whole("W");
  const size = entry(top.value, "Size");
  const index =
    entry(top.value, "Index") === undefined
      ? size !== undefined && "other" in size && /^\d+$/u.test(size.other)
        ? [0, Number(size.other)]
        : undefined
      : whole("Index");
  if (widths?.length !== 3 || widths.every((width) => width === 0)) {
    throw new Error("a cross-reference stream without a direct W of three integers");
  }
  if (index === undefined || index.length % 2 !== 0) {
    throw new Error("a cross-reference stream without a direct Index or Size");
  }
  if (entry(top.value, "DecodeParms") !== undefined) {
    throw new Error("a cross-reference stream with DecodeParms");
  }
  const filter = filters(entry(top.value, "Filter"));
  if (filter !== "none" && filter !== "FlateDecode") {
    throw new Error(`a cross-reference stream filtered by ${filter}`);
  }
  const stored = top.data ?? new Uint8Array();
  const data = filter === "none" ? stored : inflate([stored]);
  const stride = widths.reduce((sum, width) => sum + width, 0);
  const type = widths[0] ?? 0;
  /** @type {number[]} */
  const free = [];
  let row = 0;
  for (let pair = 0; pair < index.length; pair += 2) {
    const [first, count] = [index[pair] ?? 0, index[pair + 1] ?? 0];
    for (let number = first; number < first + count; number += 1) {
      if ((row + 1) * stride > data.length) {
        throw new Error("a cross-reference stream shorter than its Index");
      }
      // Type 1 when W gives the type no bytes.
      if (type > 0 && data.subarray(row * stride, row * stride + type).every((byte) => byte === 0)) {
        free.push(number);
      }
      row += 1;
    }
  }
  return free;
}

/** The trailer of the cross-reference table at `offset` of `saved` and the numbers of its `f` entries (ISO 32000-2:2020, 7.5.4, 7.5.5). @type {(saved: Uint8Array, offset: number) => [Obj, number[]]} */
function tableFree(saved, offset) {
  const bad = "the update's cross-reference section: a table the runner cannot read";
  const at = find(saved, latin1("trailer"), offset + "xref".length);
  if (at < 0) {
    throw new Error(bad);
  }
  let rows = tokens(new TextDecoder("latin1").decode(saved.subarray(offset + "xref".length, at)));
  /** @type {number[]} */
  const free = [];
  while (rows.length > 0) {
    const [head, size] = rows;
    if (head === undefined || size === undefined || !/^\d+$/u.test(head) || !/^\d+$/u.test(size)) {
      throw new Error(bad);
    }
    const [first, count] = [Number(head), Number(size)];
    const entries = rows.slice(2, 2 + 3 * count);
    rows = rows.slice(2 + 3 * count);
    const kinds = entries.filter((_word, nth) => nth % 3 === 2);
    if (entries.length !== 3 * count || kinds.some((kind) => kind !== "f" && kind !== "n")) {
      throw new Error(bad);
    }
    kinds.forEach((kind, nth) => {
      if (kind === "f") {
        free.push(first + nth);
      }
    });
  }
  const trailer = parseObject(tokens(new TextDecoder("latin1").decode(saved.subarray(at + "trailer".length))), 0)[0];
  return [trailer, free];
}

/**
 * `same` when `saved` is `source`; `rewritten` when it does not start with `source`; else
 * `appended xref=table|stream prev=ok|wrong free=N+...|none`: the kind of the section the last `startxref` of `saved`
 * names, whether its trailer's `Prev` is the last `startxref` of `source`, and the numbers but 0 of its free entries,
 * ascending (ISO 32000-2:2020, 7.5.4, 7.5.6, 7.5.8).
 * @type {(source: Uint8Array, saved: Uint8Array) => string}
 */
export function update(source, saved) {
  if (saved.length === source.length && saved.every((byte, at) => byte === source[at])) {
    return "same";
  }
  if (saved.length < source.length || source.some((byte, at) => byte !== saved[at])) {
    return "rewritten";
  }
  const [before, offset] = [startxref(source), startxref(saved)];
  if (before === undefined || offset === undefined) {
    throw new Error("the update's cross-reference section: no startxref");
  }
  /** @type {[string, Obj, number[]]} */
  let found;
  if (new TextDecoder("latin1").decode(saved.subarray(offset, offset + 4)) === "xref") {
    found = ["table", ...tableFree(saved, offset)];
  } else {
    const at = header(saved, offset);
    if (at === undefined || at[0] !== offset) {
      throw new Error("the update's cross-reference section: no object at startxref");
    }
    const top = topObject(saved, at[1])[1];
    found = ["stream", top.value, streamFree(top)];
  }
  const [kind, trailer, free] = found;
  const prev = entry(trailer, "Prev");
  const good = prev !== undefined && "other" in prev && /^\d+$/u.test(prev.other) && Number(prev.other) === before;
  const listed = [...new Set(free.filter((number) => number !== 0))].sort((left, right) => left - right).join("+");
  return `appended xref=${kind} prev=${good ? "ok" : "wrong"} free=${listed || "none"}`;
}
