// The PDF that a file on the desk is.
import type { Bookmark, Document, Optimization, SaveOptions } from "starlightpdf";
import type { Job } from "../job.svelte.ts";
import { loadLibrary, saveDocument } from "../library.ts";
import { reportOf } from "../tools/repair/reports.svelte.ts";
import { isSheets, noteSheets } from "../tools/sheets/made.ts";
import { giveUp } from "./addable.svelte.ts";
import { bytesOf, type DeskFile, type PageRef, pagesOf, pdfsOf, pristine, QUARTER, untouched } from "./file.ts";
import { addedUnder, bookmarkAt, outlineOf, writeOutline } from "./outline.ts";
import { placeImage } from "./place.ts";
import { isAgainst, openSource, type PdfSource, readPdf } from "./source.ts";

interface PdfPage extends PageRef {
  readonly source: PdfSource;
}

/** What `saveKept` saved each PDF with. */
const optimized = new WeakMap<Blob, readonly Optimization[]>();
/** What `saveAdded` saved. */
const additions = new WeakSet<Blob>();

/** Fills `made` with `pages`. */
async function gather(made: Document, pages: readonly PageRef[]): Promise<void> {
  const library = await loadLibrary();
  const found = pages.filter((page): page is PdfPage => page.source.kind === "pdf");
  const staged: Pick<PdfPage, "index" | "source">[] = [];
  // One insertion per source copies what its pages share once and keeps their links to each other.
  const staging = await library.Document.create();
  try {
    for (const [source, used] of Map.groupBy(found, (page) => page.source)) {
      const indexes = [...new Set(used.map(({ index }) => index))];
      const pdf = await openSource(source);
      try {
        await staging.insertPages(pdf, { allowLoss: true, pages: indexes });
      } finally {
        await pdf.close();
      }
      staged.push(...indexes.map((index) => ({ index, source })));
    }
    if (found.length > 0) {
      const order = found.map((page) =>
        staged.findIndex(({ index, source }) => index === page.index && source === page.source),
      );
      await made.insertPages(staging, { allowLoss: true, pages: order });
    }
  } finally {
    await staging.close();
  }
  for (const [index, { paper, source }] of pages.entries()) {
    const [size] = source.sizes;
    if (source.kind === "image" && size) {
      const { box, page } = placeImage(size, paper);
      const sheet = await made.insertBlankPage({ ...page, index });
      await sheet.drawImage(await library.Source.fromBlob(source.blob), null, null, box);
    } else if (source.kind === "blank") {
      await made.insertBlankPage({ ...size, index });
    }
  }
}

/** Adds to `pdf` the bookmarks added in `file`, each after its parent; `own` finds one that `pdf` has by its id. */
async function addBookmarks(
  pdf: Document,
  file: DeskFile,
  own: (id: string) => Promise<Bookmark | undefined>,
): Promise<void> {
  const under = addedUnder(file);
  async function add(id: string | null, parent: Bookmark | null): Promise<void> {
    for (const { id: added, page, title } of under.get(id) ?? []) {
      const target = `#page=${file.pages.findIndex((found) => found.id === page) + 1}`;
      await add(added, await pdf.addBookmark(parent, { target, title }));
    }
  }
  await add(null, null);
  for (const id of under.keys()) {
    const parent = id === null ? undefined : await own(id);
    if (id !== null && parent) {
      await add(id, parent);
    }
  }
}

/** The document of `file`, with its changes. Close it. */
export async function assemble(file: DeskFile): Promise<Document> {
  const source = pristine(file);
  const library = await loadLibrary();
  const pdf = source ? await openSource(source) : await library.Document.create();
  try {
    if (!source) {
      await gather(pdf, file.pages);
      if (file.origin) {
        const origin = await openSource(file.origin);
        try {
          await pdf.setInfoDictionary(await origin.infoDictionary());
        } finally {
          await origin.close();
        }
      }
    }
    for (const [index, { turns }] of file.pages.entries()) {
      if (turns > 0) {
        await (await pdf.page({ index })).rotateBy({ degrees: turns * QUARTER });
      }
    }
    if (Object.keys(file.info).length > 0) {
      await pdf.setInfoDictionary(file.info);
    }
    const written = source ? null : await writeOutline(pdf, outlineOf(file));
    await addBookmarks(pdf, file, async (id) => (source ? await bookmarkAt(pdf, source.id, id) : written?.get(id)));
    return pdf;
  } catch (error) {
    await pdf.close();
    throw error;
  }
}

/** What to save `file` with: what its PDFs were, as another save undoes it. */
export function optimizationsOf(file: DeskFile): Optimization[] {
  const found = new Set(pdfsOf(file).flatMap(({ optimizations }) => optimizations ?? []));
  // PNG pixels are embedded uncompressed.
  if (file.pages.some(({ source: { kind } }) => kind === "image")) {
    found.add("CompressStreams");
  }
  return [...found];
}

/** `pdf` saved with `options`, which the file made of it keeps; reports to `job` if given. */
export async function saveKept(
  pdf: Document,
  job: Job | null,
  options: SaveOptions & { readonly optimizations: readonly Optimization[] },
): Promise<Blob> {
  const blob = await saveDocument(pdf, job, options);
  optimized.set(blob, options.optimizations);
  return blob;
}

/** `pdf`, only added to, saved after the bytes it had, which stay as they were signed; reports to `job`. */
export async function saveAdded(pdf: Document, job: Job): Promise<Blob> {
  const blob = await saveDocument(pdf, job, { mode: "Incremental" });
  additions.add(blob);
  return blob;
}

/** `file` as a PDF, saved with `options`; reports to `job` if given. */
export async function build(file: DeskFile, job: Job | null = null, options: SaveOptions = {}): Promise<Blob> {
  const source = pristine(file);
  // What nothing changed stays as it is, byte for byte.
  if (source && untouched(file) && Object.keys(options).length === 0) {
    return source.blob;
  }
  const optimizations = options.optimizations ?? optimizationsOf(file);
  const pdf = await assemble(file);
  try {
    return await saveKept(pdf, job, {
      ...(file.unlocked && { cipher: "Unencrypted" as const }),
      ...options,
      optimizations,
    });
  } finally {
    await pdf.close();
  }
}

/**
 * `file` once `blob`, made of it with all its changes, takes its place; `before` is its size until then, and `password`
 * what opens it, null for nothing. Throws if `saveAdded` made `blob` and a signature did not take it.
 */
export async function remade(
  file: DeskFile,
  blob: Blob,
  before = bytesOf(file),
  password: string | null = pristine(file)?.password ?? null,
): Promise<DeskFile> {
  const read = await readPdf(file.name, blob, password ?? undefined);
  const optimizations = optimized.get(blob) ?? optimizationsOf(file);
  const isAdded = additions.has(blob);
  if (isAdded && !read.addable) {
    giveUp(file);
    const why = (await isAgainst(read)) ? "Its signatures do not permit this" : "Its signatures would not stay intact";
    throw new Error(`${why}. Nothing was changed. Apply again to save it anyway, which breaks them.`);
  }
  const repaired = pdfsOf(file)
    .map(reportOf)
    .some((report) => report.repaired || report.problems.length + report.dropped > 0);
  // Any other save breaks the signatures that are still there.
  const source = {
    ...read,
    broken: read.signed && !isAdded,
    optimizations,
    repaired: repaired && !isAdded,
    signed: read.signed && isAdded,
  };
  if (isSheets(file.origin)) {
    noteSheets(source);
  }
  const pages = pagesOf(source);
  return {
    ...file,
    before,
    bookmarks: [],
    info: {},
    origin: source,
    // The same pages stay the same, so that they stay selected.
    pages:
      pages.length === file.pages.length
        ? pages.map((page, index) => ({ ...page, id: file.pages[index]?.id ?? page.id }))
        : pages,
    unlocked: false,
  };
}
