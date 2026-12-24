// The objects of a PDF, for what the library does not tell: read by syntax.ts, and `Unreadable` wherever that is not
// certain.
import type { Document, ObjectId } from "starlightpdf";
import type { Job } from "./job.svelte.ts";
import { failedWith, loadLibrary } from "./library.ts";
import { type Dictionary, parsed, type Reference, Unreadable, type Value } from "./syntax.ts";

/** How many references lead on at most. */
const STEPS = 64;
/** How long all objects read are together at most: more takes long. */
const LONGEST = 16_777_216;
/** The end of a file, where its last cross-reference section starts (7.5.5), and how much of the file has that. */
const END = /startxref\s+(?<start>\d+)\s+%%EOF\s*$/u;
const LAST = 64;
/** The start of an indirect object (7.3.10). */
const OPENED = /^\d+ \d+ obj\b/u;
const TRAILER = "trailer";
const LATIN = new TextDecoder("latin1");

/** `unknown` always takes the safe way, and the user is told. */
export type Answer = "no" | "unknown" | "yes";

/** The objects of a PDF, until it is changed: each is read once. */
export class Objects {
  /** Once cancelled, nothing more is read. */
  readonly job: Pick<Job, "goOn" | "signal"> | null;
  readonly pdf: Document;
  #left = LONGEST;
  readonly #read = new Map<string, Value>();

  constructor(pdf: Document, job: Pick<Job, "goOn" | "signal"> | null = null) {
    this.job = job;
    this.pdf = pdf;
  }

  /** The object `id`; null for one that is missing. */
  async at({ generation, number }: ObjectId): Promise<Value> {
    const key = `${number} ${generation}`;
    const known = this.#read.get(key);
    if (known) {
      return known;
    }
    this.job?.goOn();
    if (this.#left < 0) {
      throw new Unreadable();
    }
    const text = await this.#text({ generation, number });
    this.#left -= text.length;
    if (this.#left < 0) {
      throw new Unreadable();
    }
    const value = parsed(text);
    this.#read.set(key, value);
    return value;
  }

  async #text(id: ObjectId): Promise<string> {
    try {
      return await this.pdf.object({ id });
    } catch (error) {
      throw new Unreadable("", { cause: error });
    }
  }
}

/** What `reference` leads to: the last object on the way, and what that is; `null` for one that is missing. */
export async function followed(
  objects: Objects,
  reference: Reference,
): Promise<{ readonly at: Reference; readonly value: Value }> {
  let at = reference;
  for (let steps = 0; steps < STEPS; steps += 1) {
    const value = await objects.at(at);
    if (value.kind !== "reference") {
      return { at, value };
    }
    at = value;
  }
  throw new Unreadable();
}

/** `value`, or what it refers to, which must be there. */
export async function resolved(objects: Objects, value: Value): Promise<Value> {
  if (value.kind !== "reference") {
    return value;
  }
  const { value: found } = await followed(objects, value);
  if (found.kind === "null") {
    throw new Unreadable();
  }
  return found;
}

/** Whether the object `id`, given as a dictionary, is that of a stream, which should say its `Length` (7.3.8.2). */
async function isStream(pdf: Document, id: ObjectId, { entries }: Dictionary): Promise<boolean> {
  if (entries.has("Length")) {
    return true;
  }
  try {
    const { Sink } = await loadLibrary();
    await pdf.streamData(await Sink.inMemory(), { id });
    return true;
  } catch (error) {
    if (await failedWith(error, "InvalidArgument")) {
      return false;
    }
    throw new Unreadable("", { cause: error });
  }
}

/** The dictionary that `value` is or refers to, and not that of a stream. */
export async function dictionaryOf(objects: Objects, value: Value | undefined): Promise<Dictionary> {
  if (value?.kind === "dictionary") {
    return value;
  }
  if (value?.kind === "reference") {
    const found = await followed(objects, value);
    if (found.value.kind === "dictionary" && !(await isStream(objects.pdf, found.at, found.value))) {
      return found.value;
    }
  }
  throw new Unreadable();
}

/** What the entry `key` of `dictionary` is; undefined without one, which null is too (7.3.7). */
export async function entryOf(objects: Objects, { entries }: Dictionary, key: string): Promise<Value | undefined> {
  const value = entries.get(key);
  return value === undefined || value.kind === "null" ? undefined : await resolved(objects, value);
}

/** The items of the array that the entry `key` of `dictionary` is; none without one. */
export async function itemsOf(objects: Objects, dictionary: Dictionary, key: string): Promise<readonly Value[]> {
  const value = await entryOf(objects, dictionary, key);
  if (value === undefined) {
    return [];
  }
  if (value.kind !== "array") {
    throw new Unreadable();
  }
  return value.items;
}

/** Whether `dictionary` has an entry `key`. */
export function has({ entries }: Dictionary, key: string): boolean {
  return (entries.get(key)?.kind ?? "null") !== "null";
}

/** The catalog (7.7.2). */
export async function catalogOf(objects: Objects): Promise<Dictionary> {
  return await dictionaryOf(objects, { ...(await objects.pdf.catalog()), kind: "reference" });
}

/** The trailer (7.5.5), read from the update that a save would add (7.5.6): the library does not give it. */
export async function trailerOf({ job, pdf }: Objects): Promise<Dictionary> {
  const { Sink } = await loadLibrary();
  const sink = await Sink.inMemory();
  try {
    await pdf.save(sink, job && (() => !job.signal.aborted), { breakSignatures: true, mode: "Incremental" });
  } catch (error) {
    job?.goOn();
    // Such as for a file whose table was made anew.
    throw new Unreadable("", { cause: error });
  }
  const bytes = await sink.takeBytes();
  const start = END.exec(LATIN.decode(bytes.slice(-LAST)))?.groups?.["start"];
  if (start === undefined) {
    throw new Unreadable();
  }
  const text = LATIN.decode(bytes.slice(Number(start)));
  // After a table, or the dictionary of a stream (7.5.8).
  const [head] = OPENED.exec(text) ?? [];
  const [from, to] = head
    ? [head.length, text.indexOf("stream")]
    : [text.indexOf(TRAILER) + TRAILER.length, text.lastIndexOf("startxref")];
  const trailer = parsed(text.slice(from, to));
  if (trailer.kind !== "dictionary" || !has(trailer, "Root")) {
    throw new Unreadable();
  }
  return trailer;
}

/** What `task` gives; `otherwise` if it cannot tell. */
export async function orElse<T, Otherwise>(task: Promise<T>, otherwise: Otherwise): Promise<Otherwise | T> {
  try {
    return await task;
  } catch (error) {
    if (error instanceof Unreadable) {
      return otherwise;
    }
    throw error;
  }
}
