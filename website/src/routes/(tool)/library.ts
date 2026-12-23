// What the tools share over the library. Each call that may ask or take long is given the tool's job.
import type { Document, ErrorCode, InsertPagesOptions, Page, RenderOptions, SaveOptions, Sink } from "starlightpdf";
import type { PdfInput } from "./inputs.svelte.ts";
import { Cancelled, type Job, type Question } from "./job.svelte.ts";
import { askPassword } from "./password.ts";

const QUARTER = 90;
const HALF = 180;
const UNIT = /\/UserUnit (?<value>[+\d.]+)(?: (?<generation>\d+) R)?/u;
const EXTENSION = /\.[^.]*$/u;

const LOSS = {
  confirmLabel: "Continue anyway",
  description: "Bookmarks, form fields, attachments, encryption and the like may not survive.",
  title: "Some content will be left out",
} satisfies Question;
const SIGNATURES = {
  confirmLabel: "Save anyway",
  description: "The file is signed. Saving the change makes its signatures invalid.",
  title: "Signatures will break",
} satisfies Question;

/** The library, loaded on first use, as it runs only in a browser. */
export async function loadLibrary(): Promise<typeof import("starlightpdf")> {
  return await import("starlightpdf");
}

/** Whether `error` is the library's, with `code`. */
export async function failedWith(error: unknown, code: ErrorCode): Promise<boolean> {
  const { PdfError } = await loadLibrary();
  return error instanceof PdfError && error.code === code;
}

/** What `error` says. */
export function messageOf(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

/** What `promise` gives, or why it fails, which a boundary's `failed` is not told. */
export async function outcomeOf<T>(promise: Promise<T>): Promise<{ value: T } | { why: string }> {
  try {
    return { value: await promise };
  } catch (error) {
    return { why: messageOf(error) };
  }
}

async function attempt(input: PdfInput, password: string | undefined, strict: boolean): Promise<Document | null> {
  const library = await loadLibrary();
  try {
    return await library.Document.open(input.source, null, password === undefined ? { strict } : { password, strict });
  } catch (error) {
    if (await failedWith(error, "InvalidPassword")) {
      return null;
    }
    throw error;
  }
}

/** Opens `input`, asking for its password if it is locked; throws `Cancelled` if none is given. Close the document. */
export async function openInput(input: PdfInput, { strict = false } = {}): Promise<Document> {
  let pdf = await attempt(input, input.password, strict);
  if (pdf === null) {
    const password = await askPassword({
      check: async (candidate) => {
        pdf = await attempt(input, candidate, strict);
        return pdf !== null;
      },
      name: input.name,
    });
    if (password === undefined || pdf === null) {
      throw new Cancelled();
    }
    input.password = password;
  }
  if (input.locked) {
    input.encrypted = (await pdf.encryption()).cipher !== "Unencrypted";
    input.pages = await pdf.pageCount();
  }
  return pdf;
}

/** Runs `change`, and if it fails with `code`, again with `allowed` once the user agrees to `question`. */
async function asking<T>(
  job: Job,
  code: ErrorCode,
  question: Question,
  change: (allowed: boolean) => Promise<T>,
): Promise<T> {
  try {
    return await change(job.agreed(question));
  } catch (error) {
    if (job.agreed(question) || !(await failedWith(error, code))) {
      throw error;
    }
  }
  await job.agree(question);
  return change(true);
}

/** Inserts pages of `from` into `into`, asking before it drops what `into` cannot keep. */
export async function insertPages(
  job: Job,
  into: Document,
  from: Document,
  options: InsertPagesOptions = {},
): Promise<void> {
  await asking(job, "LossRefused", LOSS, async (allowLoss) => into.insertPages(from, { ...options, allowLoss }));
}

async function toBlob(sink: Sink, type: string): Promise<Blob> {
  const bytes = await sink.takeBytes();
  // A copy, as the type of a Blob's parts excludes shared memory.
  return new Blob([bytes.slice()], { type });
}

/** Saves `pdf`, reporting to `job` and asking before it breaks signatures. */
export async function saveDocument(job: Job, pdf: Document, options: SaveOptions = {}): Promise<Blob> {
  const library = await loadLibrary();
  return await asking(job, "SignaturesWouldBreak", SIGNATURES, async (breakSignatures) => {
    const sink = await library.Sink.inMemory();
    await pdf.save(sink, job.report, { ...options, breakSignatures });
    return toBlob(sink, "application/pdf");
  });
}

/** `page` as an image, PNG unless `options` says otherwise; reports to `job` if given. */
export async function renderPage(page: Page, options: RenderOptions = {}, job: Job | null = null): Promise<Blob> {
  const library = await loadLibrary();
  const sink = await library.Sink.inMemory();
  await page.render(sink, job?.report ?? null, options);
  return toBlob(sink, `image/${(options.format ?? "Png").toLowerCase()}`);
}

export interface Size {
  readonly height: number;
  readonly width: number;
}

/** Points per unit of the page's user space (ISO 32000-2:2020, 7.7.3.3), 1 if it gives none that is valid. */
async function userUnit(pdf: Document, page: Page): Promise<number> {
  const { generation, value } = UNIT.exec(await pdf.object({ id: await page.id() }))?.groups ?? {};
  const written =
    generation === undefined
      ? value
      : await pdf.object({ id: { generation: Number(generation), number: Number(value) } });
  const unit = Number(written);
  return unit > 0 ? unit : 1;
}

/** The size in points of `page` of `pdf` as displayed: its CropBox in its UserUnit, turned by its rotation. */
export async function displayedSize(pdf: Document, page: Page): Promise<Size> {
  const box = await page.boundary();
  const unit = await userUnit(pdf, page);
  const [height, width] = [box.height * unit, box.width * unit];
  return (await page.rotation()) % HALF === QUARTER ? { height: width, width: height } : { height, width };
}

/** `name` without its extension. */
export function baseName(name: string): string {
  return name.replace(EXTENSION, "");
}
