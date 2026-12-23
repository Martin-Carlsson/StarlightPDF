// Images of the pages of the files in the trays, made only while something shows them.
import type { Document } from "starlightpdf";
import type { Input, PdfInput } from "./inputs.svelte.ts";
import { loadLibrary, openInput, outcomeOf, renderPage } from "./library.ts";
import type { Result } from "./result.svelte.ts";

/** The longer side of a thumbnail in CSS pixels, as large as any is shown. */
const THUMBNAIL = 128;
/** How many pixels are kept: some 600 thumbnails or 10 pages in the viewer at 2 pixels to a CSS pixel. */
const KEPT = 40_000_000;

export type Viewable = Input | Result;

/** The blob URL of an image, or why there is none. */
export type Outcome = { readonly url: string } | { readonly why: string };

interface Shot {
  readonly file: Viewable;
  /** The longer side in pixels. */
  readonly fit: number;
  /** Null until made. */
  outcome: Outcome | null;
  readonly page: number;
  readonly watchers: Set<(outcome: Outcome) => void>;
}

function contentOf(file: Viewable): { readonly image: Blob } | { readonly pdf: PdfInput | Result } {
  if (file.kind === "image") {
    return { image: file.file };
  }
  return file.kind === "pdf" || file.blob.type === "application/pdf" ? { pdf: file } : { image: file.blob };
}

/** How many pages `file` has; 1 while unknown. */
export function pagesOf(file: Viewable): number {
  return (file.kind === "image" ? null : file.pages) ?? 1;
}

async function openPdf(file: PdfInput | Result): Promise<Document> {
  if (file.kind === "pdf") {
    return await openInput(file);
  }
  const library = await loadLibrary();
  const { blob, password } = file;
  const source = await library.Source.fromBlob(blob);
  const pdf = await library.Document.open(source, null, { strict: false, ...(password !== undefined && { password }) });
  file.pages ??= await pdf.pageCount();
  return pdf;
}

/** `image` with its longer side at most `fit` pixels, so that a large one is decoded once. */
async function shrink(image: Blob, fit: number): Promise<Blob> {
  const bitmap = await createImageBitmap(image);
  try {
    const scale = Math.min(1, fit / Math.max(bitmap.width, bitmap.height));
    const canvas = new OffscreenCanvas(Math.ceil(bitmap.width * scale), Math.ceil(bitmap.height * scale));
    const context = canvas.getContext("2d");
    if (context) {
      context.imageSmoothingQuality = "high";
      context.drawImage(bitmap, 0, 0, canvas.width, canvas.height);
    }
    return await canvas.convertToBlob();
  } finally {
    bitmap.close();
  }
}

function keyOf(file: Viewable, page: number, fit: number): string {
  return `${file.id} ${page} ${fit}`;
}

/** The `fit` of a thumbnail on this screen. */
export function thumbnail(): number {
  return Math.ceil(THUMBNAIL * devicePixelRatio);
}

class Previews {
  readonly #forgotten = new WeakSet<Viewable>();
  /** By `keyOf`, the last watched last. */
  readonly #shots = new Map<string, Shot>();
  #making: Promise<void> | null = null;

  /** Tells `show` once there is an image of `page` of `file`, its longer side `fit` pixels, until the function given is called. */
  watch(file: Viewable, page: number, fit: number, show: (outcome: Outcome) => void): () => void {
    const key = keyOf(file, page, fit);
    const shot = this.#shots.get(key) ?? { file, fit, outcome: null, page, watchers: new Set() };
    this.#shots.delete(key);
    this.#shots.set(key, shot);
    shot.watchers.add(show);
    if (shot.outcome === null) {
      this.#making ??= this.#makeAll();
    } else {
      show(shot.outcome);
    }
    return () => {
      shot.watchers.delete(show);
    };
  }

  /** The blob URL of the thumbnail of `page`, if there is one now. */
  made(file: Viewable, page: number): string | undefined {
    const outcome = this.#shots.get(keyOf(file, page, thumbnail()))?.outcome;
    return outcome && "url" in outcome ? outcome.url : undefined;
  }

  /** Lets go of the images of `file`, which left its tray. */
  forget(file: Viewable): void {
    this.#forgotten.add(file);
    for (const [key, shot] of this.#shots) {
      if (shot.file === file) {
        this.#drop(key, shot);
      }
    }
  }

  #drop(key: string, { outcome }: Shot): void {
    this.#shots.delete(key);
    if (outcome && "url" in outcome) {
      URL.revokeObjectURL(outcome.url);
    }
  }

  /** What to make next: the largest, as the viewer waits for it, then more of the file that is `open`. */
  #next(open: Viewable | null): Shot | undefined {
    const wanted = [...this.#shots.values()].filter(({ outcome, watchers }) => outcome === null && watchers.size > 0);
    const largest = Math.max(...wanted.map(({ fit }) => fit));
    const first = wanted.filter(({ fit }) => fit === largest);
    return first.find(({ file }) => file === open) ?? first[0];
  }

  async #makeAll(): Promise<void> {
    for (let shot = this.#next(null); shot; shot = this.#next(null)) {
      await this.#makeOf(shot.file);
    }
    this.#making = null;
  }

  /** Makes the images wanted of `file`, opened once, until another file's come first. */
  async #makeOf(file: Viewable): Promise<void> {
    const content = contentOf(file);
    const opened: Document[] = [];
    async function make({ fit, page }: Shot): Promise<Blob> {
      if ("image" in content) {
        return await shrink(content.image, fit);
      }
      const pdf = opened[0] ?? (await openPdf(content.pdf));
      opened[0] = pdf;
      return await renderPage(await pdf.page({ index: page }), { fit });
    }
    try {
      for (let shot = this.#next(file); shot?.file === file; shot = this.#next(file)) {
        this.#settle(shot, await outcomeOf(make(shot)));
      }
    } finally {
      await opened[0]?.close();
    }
  }

  #settle(shot: Shot, made: { readonly value: Blob } | { readonly why: string }): void {
    if (this.#forgotten.has(shot.file)) {
      shot.outcome = { why: "The file was removed" };
    } else {
      shot.outcome = "why" in made ? made : { url: URL.createObjectURL(made.value) };
    }
    for (const show of shot.watchers) {
      show(shot.outcome);
    }
    this.#trim();
  }

  /** Drops what is not shown, the longest unseen first, down to what is `KEPT`. */
  #trim(): void {
    let pixels = 0;
    for (const { fit, outcome } of this.#shots.values()) {
      pixels += outcome ? fit * fit : 0;
    }
    for (const [key, shot] of this.#shots) {
      if (shot.watchers.size === 0 && (shot.outcome === null || pixels > KEPT)) {
        pixels -= shot.outcome ? shot.fit * shot.fit : 0;
        this.#drop(key, shot);
      }
    }
  }
}

// One for the page, as the workspace.
export const previews = new Previews();
