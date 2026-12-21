// Reads a saved file's layout and size, for `read=layout` and `read=size`, and checks a save without rendering.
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
  const text = new TextDecoder("latin1").decode(saved);
  const digits = /^[\0\t\n\f\r ]*([0-9]+)/u.exec(text.slice(text.lastIndexOf("startxref") + "startxref".length));
  if (!text.includes("startxref") || digits?.[1] === undefined || Number(digits[1]) > saved.length) {
    throw new Error(bad);
  }
  const offset = Number(digits[1]);
  if (text.startsWith("xref", offset)) {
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
