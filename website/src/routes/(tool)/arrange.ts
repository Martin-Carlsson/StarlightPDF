import type { Sink, Source } from "starlightpdf";

/** A thumbnail's longer side in pixels. */
const FIT = 320;
const QUARTER = 90;

async function takeBlob(sink: Sink, type: string): Promise<Blob> {
  const bytes = await sink.takeBytes();
  // A copy, as the type of a Blob's parts excludes shared memory.
  return new Blob([bytes.slice()], { type });
}

/** A page of an opened file. */
export interface Entry {
  /** Its index in `source`. */
  readonly index: number;
  readonly name: string;
  readonly source: Source;
  /** A blob URL. */
  readonly thumbnail: string;
  /** The clockwise quarter turns added, 0 to 3. */
  readonly turns: number;
}

export async function openPages(file: File): Promise<Entry[]> {
  const library = await import("starlightpdf");
  const source = await library.Source.fromBytes(new Uint8Array(await file.arrayBuffer()));
  const pdf = await library.Document.open(source);
  try {
    const images = await Array.fromAsync({ length: await pdf.pageCount() }, async (_, index) => {
      const page = await pdf.page({ index });
      const sink = await library.Sink.inMemory();
      await page.render(sink, null, { fit: FIT });
      return takeBlob(sink, "image/png");
    });
    return images.map((image, index) => ({
      index,
      name: `${file.name} page ${index + 1}`,
      source,
      thumbnail: URL.createObjectURL(image),
      turns: 0,
    }));
  } finally {
    await pdf.close();
  }
}

/** One PDF of `entries`, or null where that drops content and `allowLoss` is false. */
export async function merge(entries: readonly Entry[], allowLoss: boolean): Promise<Blob | null> {
  const library = await import("starlightpdf");
  const files = Map.groupBy(entries, ({ source }) => source);
  const staged = [...files.values()].flat();
  // One insertion per file copies what its pages share once and keeps their links to each other.
  const staging = await library.Document.create();
  const merged = await library.Document.create();
  try {
    await Array.fromAsync(files, async ([source, pages]) => {
      const pdf = await library.Document.open(source);
      try {
        await staging.insertPages(pdf, { allowLoss, pages: pages.map(({ index }) => index) });
      } finally {
        await pdf.close();
      }
    });
    await merged.insertPages(staging, { allowLoss, pages: entries.map((entry) => staged.indexOf(entry)) });
    await Array.fromAsync(entries, async ({ turns }, index) => {
      if (turns > 0) {
        const page = await merged.page({ index });
        await page.rotateBy({ degrees: turns * QUARTER });
      }
    });
    const sink = await library.Sink.inMemory();
    await merged.save(sink);
    return await takeBlob(sink, "application/pdf");
  } catch (error) {
    if (error instanceof library.PdfError && error.code === "LossRefused") {
      return null;
    }
    throw error;
  } finally {
    await staging.close();
    await merged.close();
  }
}
