// What the desk and the tools share over the library.
import type { Document, ErrorCode, Page, RenderOptions, SaveOptions, Sink } from "starlightpdf";
import type { Job } from "./job.svelte.ts";

const QUARTER = 90;
const HALF = 180;
const UNIT = /\/UserUnit (?<value>[+\d.]+)(?: (?<generation>\d+) R)?/u;
const UNSUPPORTED = "It uses something that is not supported yet.";
export const NOT_LOADED = "The PDF tools could not be loaded. Check your connection.";
const PERIOD = /\.$/u;
const EXTENSION = /\.[^.]*$/u;

/** Whether the library has answered: importing it does not tell, as it runs in a worker. */
let answers = false;

/** The library, loaded on first use, as it runs only in a browser. */
export async function loadLibrary(): Promise<typeof import("starlightpdf")> {
  try {
    const library = await import("starlightpdf");
    if (!answers) {
      await library.libraryVersion();
      answers = true;
    }
    return library;
  } catch (error) {
    throw new Error(NOT_LOADED, { cause: error });
  }
}

/** Whether `error` is the library's, with `code`. */
export async function failedWith(error: unknown, code: ErrorCode): Promise<boolean> {
  const library = await loadLibrary().catch(() => null);
  return library !== null && error instanceof library.PdfError && error.code === code;
}

const DAMAGED = "This is not a PDF, or it is damaged.";
const GONE = "It cannot be read any more: add it again.";
const TOO_LARGE = "It is too large or too complex.";
/** What the library's codes mean to someone who does not know PDF. */
const CODES: Readonly<Record<string, string>> = {
  BudgetExceeded: TOO_LARGE,
  CapabilityMissing: UNSUPPORTED,
  InvalidHeader: DAMAGED,
  Io: GONE,
  LimitExceeded: TOO_LARGE,
  Malformed: DAMAGED,
  NotImplemented: UNSUPPORTED,
  Unsupported: UNSUPPORTED,
};
/** The browser's errors, by name, once a file is gone from the device. */
const GONE_ERRORS = new Set(["NotFoundError", "NotReadableError"]);

/** What `error` says itself; for the user, `plainly`. */
export function messageOf(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

/** Why `error` happened, for the user: in plain words, then what the library says. */
export function plainly(error: unknown): string {
  // Errors that name a file have the library's as their cause.
  let cause = error;
  while (cause instanceof Error && cause.cause instanceof Error) {
    ({ cause } = cause);
  }
  const said = messageOf(error);
  if (cause instanceof Error && "code" in cause && typeof cause.code === "string") {
    const plain = CODES[cause.code];
    return plain === undefined ? said : `${plain} (${said})`;
  }
  return cause instanceof Error && GONE_ERRORS.has(cause.name) ? GONE : `${said.replace(PERIOD, "")}.`;
}

/** What `promise` gives, or why it fails, which a boundary's `failed` is not told. */
export async function outcomeOf<T>(promise: Promise<T>): Promise<{ value: T } | { why: string }> {
  try {
    return { value: await promise };
  } catch (error) {
    return { why: plainly(error) };
  }
}

async function toBlob(sink: Sink, type: string): Promise<Blob> {
  const bytes = await sink.takeBytes();
  // A copy, as the type of a Blob's parts excludes shared memory.
  return new Blob([bytes.slice()], { type });
}

/** Saves `pdf`, whose signatures, if it has any, break; reports to `job` if given. */
export async function saveDocument(pdf: Document, job: Job | null = null, options: SaveOptions = {}): Promise<Blob> {
  const library = await loadLibrary();
  const sink = await library.Sink.inMemory();
  await pdf.save(sink, job?.report ?? null, { ...options, breakSignatures: true });
  return toBlob(sink, "application/pdf");
}

/** `page` as an image, PNG unless `options` says otherwise; reports to `job` if given. */
export async function renderPage(
  page: Page,
  options: RenderOptions = {},
  job: Pick<Job, "report"> | null = null,
): Promise<Blob> {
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
