// What the pages on the desk come from. A source never changes.
import type { Deviation, Document, Optimization } from "starlightpdf";
import { Cancelled } from "../job.svelte.ts";
import { displayedSize, failedWith, loadLibrary, type Size } from "../library.ts";
import { askPassword } from "../password.ts";
import { type Bookmark, readOutline } from "./outline.ts";

const IMAGE = /\.(?:jpe?g|png)$/iu;
/** What a catalog entry holds that a rebuilt file loses (ISO 32000-2:2020, 7.7.2). */
const LOST: readonly (readonly [entry: RegExp, name: string])[] = [
  [/\/AcroForm\b/u, "form fields"],
  [/\/(?:AF|EmbeddedFiles)\b/u, "attachments"],
  [/\/StructTreeRoot\b/u, "accessibility tags"],
  [/\/(?:AA|JavaScript|OpenAction)\b/u, "actions"],
];
/** The object that has the catalog's name trees, which are also one of its entries (7.7.4). */
const NAMES = /\/Names (?<number>\d+) (?<generation>\d+) R/u;

/** Lost too, but one by one (outline.ts). */
const OUTLINE = /\/Outlines\b/u;
/** The entries that are kept, made anew or lost by name (7.7.2): any other is lost without one. */
const KNOWN: ReadonlySet<string> = new Set([
  "AA",
  "AF",
  "AcroForm",
  "Dests",
  "Extensions",
  "Lang",
  "MarkInfo",
  "Metadata",
  "Names",
  "OCProperties",
  "OpenAction",
  "Outlines",
  "OutputIntents",
  "PageLabels",
  "PageLayout",
  "PageMode",
  "Pages",
  "StructTreeRoot",
  "Type",
  "URI",
  "Version",
  "ViewerPreferences",
]);
/** What an object is written with (7.3): the library escapes parentheses in strings. */
const TOKEN = /\((?:\\.|[^\\)])*\)|<<|>>|<[^<>]*>|[[\]]|\/?[^\s()<>[\]/]+/gsu;

interface Origin {
  readonly id: string;
  readonly name: string;
  /** The size of each page as shown, in points unless said otherwise. */
  readonly sizes: readonly Size[];
}

/** What is known of a PDF only once it is open. */
interface Inside {
  /** What a file rebuilt from its pages leaves out besides bookmarks and its password, by name. */
  loses: readonly string[];
  /** How many more problems there are than `problems` holds. */
  moreProblems: number;
  /** Its bookmarks. */
  outline: readonly Bookmark[];
  /** What was tolerated on opening it. */
  problems: readonly Deviation[];
  /** Whether it has signatures that a save would break. */
  signed: boolean;
}

/** Of a PDF that `asks`: the copy of it that has what was typed into its files (seal.ts), as long as any needs it. */
export interface Seal {
  readonly blob: Blob;
  readonly id: string;
  /** What is in it; null until it is read again. */
  readonly text: string | null;
}

/** Of one that `asks` and comes back from the device, what is `Inside` is not there until it is open again (`recall`). */
export interface PdfSource extends Inside, Origin {
  /** Whether it opens only with a password. */
  readonly asks: boolean;
  /** Always the same bytes; where they are changes once they are kept on the device. */
  blob: Blob;
  readonly encrypted: boolean;
  readonly kind: "pdf";
  /** Of one saved on the desk, what it was saved with, for the next save; else null. */
  readonly optimizations: readonly Optimization[] | null;
  /** What opens it, if it `asks` and the user has said it since the page was opened. It is never kept. */
  password: string | undefined;
  /** Whether it was made of PDFs with problems, which it has no more. */
  readonly repaired: boolean;
  seal: Seal | null;
  /** Whether it has signatures that a change on the desk broke. */
  readonly broken: boolean;
}

/** A JPEG or PNG; its size is in pixels. */
export interface ImageSource extends Origin {
  /** As that of a PDF. */
  blob: Blob;
  readonly kind: "image";
}

export interface BlankSource extends Origin {
  readonly kind: "blank";
}

export type Source = BlankSource | ImageSource | PdfSource;

export function isImage(file: File): boolean {
  return IMAGE.test(file.name);
}

/** `blob` as a PDF, tolerating what is wrong with it; null if `password` does not open it. */
async function attempt(blob: Blob, password: string | undefined): Promise<Document | null> {
  const library = await loadLibrary();
  const source = await library.Source.fromBlob(blob);
  try {
    return await library.Document.open(source, null, { strict: false, ...(password !== undefined && { password }) });
  } catch (error) {
    if (await failedWith(error, "InvalidPassword")) {
      return null;
    }
    throw error;
  }
}

/** Hears of a source that does not open any more: its bytes are gone from the device, or the library changed. */
export const unopened: { hear: ((source: PdfSource) => void) | null } = { hear: null };

/** The document of `source`, without the desk's changes. Close it. */
export async function openSource(source: PdfSource): Promise<Document> {
  const { PdfError } = await loadLibrary();
  try {
    const pdf = await attempt(source.blob, source.password);
    if (pdf !== null) {
      return pdf;
    }
  } catch (error) {
    if (error instanceof PdfError) {
      unopened.hear?.(source);
    }
    throw error;
  }
  throw new Error(`${source.name} needs its password`);
}

/** Whether `password` opens `source`. */
export async function opensWith({ blob }: PdfSource, password: string): Promise<boolean> {
  const pdf = await attempt(blob, password);
  await pdf?.close();
  return pdf !== null;
}

/** Which `ErrorCode` `task` fails with, of those of interest here. */
async function refused(task: Promise<unknown>, code: "LossRefused" | "SignaturesWouldBreak"): Promise<boolean> {
  try {
    await task;
    return false;
  } catch (error) {
    return await failedWith(error, code);
  }
}

/** The keys of the dictionary written as `object`. */
export function keysOf(object: string): string[] {
  const keys: string[] = [];
  let depth = 0;
  let valued = true;
  for (const [token] of object.matchAll(TOKEN)) {
    if (token === ">>" || token === "]") {
      depth -= 1;
    } else {
      if (depth === 1) {
        valued = !(valued && token.startsWith("/"));
        if (!valued) {
          keys.push(token.slice(1));
        }
      }
      depth += token === "<<" || token === "[" ? 1 : 0;
    }
  }
  return keys;
}

/** What a file rebuilt from the pages of `pdf` leaves out: the library tells only that it is something. */
async function lossesOf(pdf: Document, encrypted: boolean): Promise<string[]> {
  const library = await loadLibrary();
  const trial = await library.Document.create();
  try {
    if (!(await refused(trial.insertPages(pdf), "LossRefused"))) {
      return [];
    }
  } finally {
    await trial.close();
  }
  const catalog = await pdf.object({ id: await pdf.catalog() });
  const { generation, number } = NAMES.exec(catalog)?.groups ?? {};
  const names =
    number === undefined ? "" : await pdf.object({ id: { generation: Number(generation), number: Number(number) } });
  const found = LOST.filter(([entry]) => entry.test(catalog + names)).map(([, name]) => name);
  const told = found.length > 0 || encrypted || OUTLINE.test(catalog);
  return told && keysOf(catalog).every((key) => KNOWN.has(key)) ? found : [...found, "document settings"];
}

/** Whether a save would break signatures; it is cancelled before it writes. */
async function isSigned(pdf: Document): Promise<boolean> {
  const { Sink } = await loadLibrary();
  return await refused(
    pdf.save(await Sink.inMemory(), () => false),
    "SignaturesWouldBreak",
  );
}

async function insideOf(pdf: Document, id: string, encrypted: boolean): Promise<Inside> {
  return {
    loses: await lossesOf(pdf, encrypted),
    moreProblems: await pdf.droppedWarnings(),
    outline: await readOutline(pdf, id),
    problems: await Array.fromAsync(pdf.warnings()),
    signed: await isSigned(pdf),
  };
}

/** Knows `source`, which `password` opens, as it did before the page was closed. */
export async function recall(source: PdfSource, password: string): Promise<void> {
  source.password = password;
  const pdf = await openSource(source);
  try {
    const inside = await insideOf(pdf, source.id, source.encrypted);
    Object.assign(source, { ...inside, signed: inside.signed && !source.broken });
  } finally {
    await pdf.close();
  }
}

/** The PDF in `blob`, whose `password`, if it takes another, the user is asked for; throws `Cancelled` if they give none. */
export async function readPdf(name: string, blob: Blob, password?: string): Promise<PdfSource> {
  let known = password;
  let pdf = await attempt(blob, known);
  if (pdf === null) {
    known = await askPassword({
      check: async (candidate) => {
        pdf = await attempt(blob, candidate);
        return pdf !== null;
      },
      name,
    });
  }
  if (pdf === null) {
    throw new Cancelled();
  }
  try {
    const sizes: Size[] = [];
    const count = await pdf.pageCount();
    for (let index = 0; index < count; index += 1) {
      sizes.push(await displayedSize(pdf, await pdf.page({ index })));
    }
    if (count === 0) {
      throw new Error("It has no pages");
    }
    const id = crypto.randomUUID();
    const encrypted = (await pdf.encryption()).cipher !== "Unencrypted";
    return {
      ...(await insideOf(pdf, id, encrypted)),
      asks: encrypted && known !== undefined,
      blob,
      broken: false,
      encrypted,
      id,
      kind: "pdf",
      name,
      optimizations: null,
      password: known,
      repaired: false,
      seal: null,
      sizes,
    };
  } finally {
    await pdf.close();
  }
}

/** The JPEG or PNG in `blob`, turned as its orientation says. */
export async function readImage(name: string, blob: Blob): Promise<ImageSource> {
  try {
    const image = await createImageBitmap(blob);
    const { height, width } = image;
    image.close();
    return { blob, id: crypto.randomUUID(), kind: "image", name, sizes: [{ height, width }] };
  } catch (error) {
    throw new Error("It is not an image this browser reads", { cause: error });
  }
}

export function blank(size: Size): BlankSource {
  return { id: crypto.randomUUID(), kind: "blank", name: "Blank page", sizes: [size] };
}
