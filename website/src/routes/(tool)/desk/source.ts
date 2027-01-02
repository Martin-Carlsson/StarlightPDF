// What the pages on the desk come from. A source never changes.
import type { Deviation, Document, Optimization, Page, SignatureInfo } from "starlightpdf";
import { whyNever } from "../editor/fillable.ts";
import { Cancelled } from "../job.svelte.ts";
import { failedWith, loadLibrary, type Size } from "../library.ts";
import { catalogOf, dictionaryOf, entryOf, has, Objects, orElse } from "../objects.ts";
import { askPassword } from "../password.ts";
import { type Bookmark, readOutline } from "./outline.ts";

const [QUARTER, HALF] = [90, 180];
const IMAGE = /\.(?:jpe?g|png)$/iu;
/** The name of a form among what is lost. */
export const FORM = "form fields";
/** What an entry of the catalog, or a name tree of it, holds that a rebuilt file loses (ISO 32000-2:2020, 7.7.2, 7.7.4). */
const LOST: readonly (readonly [keys: readonly string[], name: string])[] = [
  [["AcroForm"], FORM],
  [["AF", "EmbeddedFiles"], "attachments"],
  [["StructTreeRoot"], "accessibility tags"],
  [["AA", "JavaScript", "OpenAction"], "actions"],
];
/** What is lost if the catalog cannot be told. */
const UNREAD = "parts that cannot be read";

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
/** The certifying signatures that no annotation may follow (ISO 32000-2:2020, 12.8.2.2). */
const CLOSED: ReadonlySet<SignatureInfo["kind"]> = new Set(["Certification", "CertificationForms"]);

interface Origin {
  readonly id: string;
  readonly name: string;
  /** The size of each page as shown, in points unless said otherwise. */
  readonly sizes: readonly Size[];
}

/** What is known of a PDF only once it is open. */
interface Inside {
  /** Whether it is signed, and annotations can be added after what was signed. */
  addable: boolean;
  /** Whether it has a field of a kind that can be filled here; null if the device did not keep it (forms.svelte.ts). */
  fillable: boolean | null;
  /** Whether it has a form. */
  formed: boolean;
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
  return await orElse(namedLosses(pdf, encrypted), [...((await hasFields(pdf)) ? [FORM] : []), UNREAD]);
}

async function namedLosses(pdf: Document, encrypted: boolean): Promise<string[]> {
  const objects = new Objects(pdf);
  const catalog = await catalogOf(objects);
  const trees = has(catalog, "Names") ? [await dictionaryOf(objects, catalog.entries.get("Names"))] : [];
  const found = LOST.filter(([keys]) => [catalog, ...trees].some((its) => keys.some((key) => has(its, key)))).map(
    ([, name]) => name,
  );
  const told = found.length > 0 || encrypted || has(catalog, "Outlines");
  return told && [...catalog.entries.keys()].every((key) => KNOWN.has(key)) ? found : [...found, "document settings"];
}

/** Whether `pdf` has a field; if its form cannot be read too. */
async function hasFields(pdf: Document): Promise<boolean> {
  try {
    const { done } = await pdf.fields()[Symbol.asyncIterator]().next();
    return done !== true;
  } catch {
    return true;
  }
}

/** Whether a save would break signatures; it is cancelled before it writes. */
async function isSigned(pdf: Document): Promise<boolean> {
  const { Sink } = await loadLibrary();
  return await refused(
    pdf.save(await Sink.inMemory(), () => false),
    "SignaturesWouldBreak",
  );
}

/** Whether `pdf` has a field that can be filled; if its form cannot be read too, as the editor says why. */
async function hasFillable(pdf: Document): Promise<boolean> {
  try {
    for await (const field of pdf.fields()) {
      if (whyNever((await field.info()).kind) === null) {
        return true;
      }
    }
    return false;
  } catch {
    return true;
  }
}

/** Whether `source` has a field that can be filled, as the library says. */
export async function asksFillable(source: PdfSource): Promise<boolean> {
  const pdf = await openSource(source);
  try {
    return await hasFillable(pdf);
  } finally {
    await pdf.close();
  }
}

/** Whether every signature of `pdf` is intact and allows what came after it. */
async function isIntact(pdf: Document): Promise<boolean> {
  for await (const signature of pdf.signatures()) {
    const { changes, intact } = await signature.verify();
    if (!intact || changes === "Disallowed") {
      return false;
    }
  }
  return true;
}

/** Whether a save can only add to `pdf`; it is cancelled before it writes. */
async function isAppendable(pdf: Document): Promise<boolean> {
  const { Sink } = await loadLibrary();
  try {
    await pdf.save(await Sink.inMemory(), () => false, { mode: "Incremental" });
    return true;
  } catch (error) {
    return await failedWith(error, "Cancelled");
  }
}

/** Whether annotations can be added to `pdf`, which is signed, after what was signed. */
async function takesMore(pdf: Document): Promise<boolean> {
  try {
    if (!((await isAppendable(pdf)) && (await isIntact(pdf)))) {
      return false;
    }
    const kinds: SignatureInfo["kind"][] = [];
    for await (const signature of pdf.signatures()) {
      kinds.push((await signature.info()).kind);
    }
    return kinds.length > 0 && !kinds.some((kind) => CLOSED.has(kind));
  } catch {
    // Such as a signature that the library cannot check.
    return false;
  }
}

/** Whether a signature of `source` does not allow what came after it, as the library says. */
export async function isAgainst(source: PdfSource): Promise<boolean> {
  const pdf = await openSource(source);
  try {
    for await (const signature of pdf.signatures()) {
      if ((await signature.verify()).changes === "Disallowed") {
        return true;
      }
    }
    return false;
  } finally {
    await pdf.close();
  }
}

async function insideOf(pdf: Document, id: string, encrypted: boolean): Promise<Inside> {
  const signed = await isSigned(pdf);
  const loses = await lossesOf(pdf, encrypted);
  return {
    addable: signed && (await takesMore(pdf)),
    fillable: await hasFillable(pdf),
    formed: loses.includes(FORM) || (await hasFields(pdf)),
    loses,
    moreProblems: await pdf.droppedWarnings(),
    outline: await readOutline(pdf, id),
    problems: await Array.fromAsync(pdf.warnings()),
    signed,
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

/** Points per unit of the page's user space (7.7.3.3), 1 if it gives none that is valid. */
async function userUnit(pdf: Document, page: Page): Promise<number> {
  const objects = new Objects(pdf);
  const unit = await entryOf(
    objects,
    await dictionaryOf(objects, { ...(await page.id()), kind: "reference" }),
    "UserUnit",
  );
  return unit?.kind === "number" && unit.value > 0 ? unit.value : 1;
}

/** The size in points of `page` of `pdf` as displayed: its CropBox in its UserUnit, turned by its rotation. */
async function displayedSize(pdf: Document, page: Page): Promise<Size> {
  const box = await page.boundary();
  const unit = await orElse(userUnit(pdf, page), 1);
  const [height, width] = [box.height * unit, box.width * unit];
  return (await page.rotation()) % HALF === QUARTER ? { height: width, width: height } : { height, width };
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
