// Annotations and those that belong to them, which go together.
import type { Annotation, Document } from "starlightpdf";
import type { Job } from "../../job.svelte.ts";
import { loadLibrary } from "../../library.ts";
import { catalogOf, Objects, orElse, trailerOf } from "../../objects.ts";
import { type Dictionary, Unreadable, type Value, within } from "../../syntax.ts";
import { isTagged, repliedTo, type Written } from "./written.ts";

/** How many objects are searched for traces at most. */
const MOST = 20_000;
/** The entries of an annotation that have text (ISO 32000-2:2020, 12.5.2, 12.5.6.2). */
const TEXTS = ["AP", "Contents", "RC", "Subj", "T"];
/** The entries of an appearance that have none, though others may use them too (7.8.3, 11.6.6). */
const TEXTLESS: ReadonlySet<string> = new Set(
  "ColorSpace ExtGState Font Group OC Pattern ProcSet Properties Shading".split(" "),
);

export interface Threaded {
  readonly annotation: Annotation;
  /** Null if which it is is not known. */
  readonly written: Written | null;
}

/** What came of removing annotations. */
export interface Removed {
  /** How many went, with those that belong to them. */
  readonly count: number;
  /** How many could not be removed. */
  readonly kept: number;
  /** Whether something in the file may still refer to them, and so keep their text, or may be a reply to them. */
  readonly traced: boolean;
}

type Own = Pick<Threaded, "written">;

/** `found`, by the number of what they reply to. */
export function repliesOf<T extends Own>(found: readonly T[]): ReadonlyMap<number | string | null, readonly T[]> {
  return Map.groupBy(found, ({ written }) => written?.to ?? null);
}

/** `gone` and all on their page that belong to them, directly or not. */
export function threadOf<T extends Own>(
  gone: readonly T[],
  replies: ReadonlyMap<number | string | null, readonly T[]>,
): Set<T> {
  const thread = new Set(gone);
  // It grows meanwhile.
  for (const { written } of thread) {
    for (const reply of written === null || written.number === null ? [] : (replies.get(written.number) ?? [])) {
      thread.add(reply);
    }
  }
  return thread;
}

/** Tells of an annotation whether its replies on its page are surely all, by what each of all `pages` has. */
export function surelyAll(pages: readonly (readonly Written[] | null)[]): (one: Written | null) => boolean {
  const all = pages.flatMap((page) => page ?? []);
  if (pages.includes(null) || all.some(({ to }) => to === "unknown")) {
    return () => false;
  }
  const across: ReadonlySet<number> = new Set(
    pages.flatMap((page) => {
      const here = new Set(page?.map(({ number }) => number));
      return (page ?? []).flatMap(({ to }) => (typeof to === "number" && !here.has(to) ? [to] : []));
    }),
  );
  return (one) => one !== null && (one.number === null || !across.has(one.number));
}

/** The numbers of the objects that have an annotation, or its text. */
async function keepersOf(objects: Objects, written: Written | null): Promise<ReadonlySet<number>> {
  if (written === null) {
    throw new Unreadable();
  }
  const { entries } = written.dictionary;
  const found = new Set(written.number === null ? [] : [written.number]);
  const left = TEXTS.flatMap((key) => entries.get(key) ?? []);
  for (let next = left.pop(); next; next = left.pop()) {
    if (next.kind === "reference" && !found.has(next.number)) {
      found.add(next.number);
      left.push(await objects.at(next));
    } else if (next.kind === "array" || next.kind === "dictionary") {
      for (const [key, value] of next.kind === "array" ? next.items.entries() : next.entries) {
        if (typeof key === "number" || !TEXTLESS.has(key)) {
          left.push(value);
        }
      }
    }
  }
  return found;
}

/** Whether something that `top` leads to refers to one of the objects `numbers`; throws `Unreadable` if it may. */
async function refersTo(objects: Objects, top: Dictionary, numbers: ReadonlySet<number>): Promise<boolean> {
  const found = new Set<number>();
  const left: Value[] = [top];
  for (let next = left.pop(); next; next = left.pop()) {
    const value = next.kind === "reference" ? await objects.at(next) : next;
    for (const part of within(value)) {
      if (part.kind === "dictionary") {
        // One that cannot be told may be a reply to what is gone.
        await repliedTo(objects, part);
      } else if (part.kind === "reference" && !found.has(part.number)) {
        found.add(part.number);
        left.push(part);
        if (numbers.has(part.number)) {
          return true;
        }
      }
    }
    if (found.size > MOST) {
      throw new Unreadable();
    }
  }
  return false;
}

/** Whether what the PDF is saved with may refer to one of the objects `numbers`, or be a reply to them. */
async function mayStay(objects: Objects, numbers: ReadonlySet<number>, isNew: boolean): Promise<boolean> {
  async function search(): Promise<boolean> {
    return await refersTo(objects, await (isNew ? catalogOf(objects) : trailerOf(objects)), numbers);
  }
  return await orElse(search(), true);
}

/** Deletes `gone`, of any page of `pdf`; one that `isNew`, so not opened, has no trailer, but only text beside its catalog. */
export async function removeAll(pdf: Document, gone: ReadonlySet<Threaded>, job: Job, isNew = false): Promise<Removed> {
  const before = new Objects(pdf, job);
  const isPlain = (await isTagged(before)) === "no";
  const keepers = new Map<Threaded, ReadonlySet<number> | null>();
  for (const one of gone) {
    keepers.set(one, await orElse(keepersOf(before, one.written), null));
  }
  let kept = 0;
  for (const one of gone) {
    const { annotation } = one;
    try {
      if (!isPlain) {
        // The tags may keep it: then without its text, if the library can.
        await annotation.setInfo({ author: "", contents: "" }).catch(() => undefined);
      }
      await annotation.delete();
    } catch (error) {
      if (!(error instanceof (await loadLibrary()).PdfError)) {
        throw error;
      }
      kept += 1;
      keepers.delete(one);
    }
  }
  const numbers = new Set<number>();
  for (const its of keepers.values()) {
    for (const number of its ?? []) {
      numbers.add(number);
    }
  }
  const traced = [...keepers.values()].includes(null) || (await mayStay(new Objects(pdf, job), numbers, isNew));
  return { count: keepers.size, kept, traced };
}
