// Images of the pages of sources, made only while something shows them.
import type { Document, Page } from "starlightpdf";
import { type ImageSource, openSource, type PdfSource } from "./desk/source.ts";
import { type Retype, retypeAll } from "./editor/retype.ts";
import { NOT_LOADED, outcomeOf, renderPage } from "./library.ts";
import type { Made, Wanted } from "./shrink-worker.ts";

/** The longer side of a thumbnail in CSS pixels, as large as any is shown. */
const THUMBNAIL = 128;
/** How many pixels are kept: a page of the editor at its largest, 6700 by 6700 if square, and hundreds of thumbnails. */
const KEPT = 60_000_000;

export type Viewable = ImageSource | PdfSource;

/** The blob URL of an image, or why there is none. */
export type Outcome = { readonly url: string } | { readonly why: string };

interface Look {
  /** The longer side in pixels. */
  readonly fit: number;
  /** What is typed in place of paragraphs of the page; one that the library refuses stays as it is. */
  readonly retypes?: readonly Retype[];
  /** Whether it is without the page's crop. */
  readonly whole?: boolean;
}

interface Shot extends Required<Look> {
  readonly file: Viewable;
  /** Null until made. */
  outcome: Outcome | null;
  readonly page: number;
  /** Whether its making was ended, as nothing showed it. */
  stopped: boolean;
  readonly watchers: Set<(outcome: Outcome) => void>;
}

/** `page` as an image without its crop, its longer side `fit` pixels. */
async function uncropped(page: Page, fit: number, job: Parameters<typeof renderPage>[2]): Promise<Blob> {
  const crop = await page.boundary();
  await page.setBoundary(await page.boundary({ kind: "Media" }));
  try {
    return await renderPage(page, { fit }, job);
  } finally {
    await page.setBoundary(crop);
  }
}

/** `image` with its longer side at most `fit` pixels, so that a large one is decoded once. */
async function shrink(image: Blob, fit: number): Promise<Blob> {
  const worker = new Worker(new URL("shrink-worker.ts", import.meta.url), { type: "module" });
  try {
    return await new Promise((done, fail) => {
      worker.addEventListener("message", ({ data }: MessageEvent<Made>) => {
        if ("error" in data) {
          fail(data.error);
        } else {
          done(data.preview);
        }
      });
      worker.addEventListener("error", () => fail(new Error(NOT_LOADED)));
      worker.postMessage({ fit, image } satisfies Wanted);
    });
  } finally {
    worker.terminate();
  }
}

/** The pixels of the image of `page` of `file` with a longer side of `fit`. */
function pixelsOf({ file: { sizes }, fit, page }: Shot): number {
  const { height, width } = sizes[page] ?? { height: 1, width: 1 };
  return (fit * fit * Math.min(height, width)) / Math.max(height, width);
}

function keyOf(file: Viewable, page: number, { fit, retypes = [], whole = false }: Look): string {
  return `${file.id} ${page} ${fit}${whole ? " whole" : ""}${retypes.length > 0 ? JSON.stringify(retypes) : ""}`;
}

/** The `fit` of a thumbnail on this screen. */
export function thumbnail(): number {
  return Math.ceil(THUMBNAIL * devicePixelRatio);
}

class Previews {
  /** Of the sources that `keep` let go of. */
  readonly #forgotten = new Set<string>();
  /** By `keyOf`, the last watched last. */
  readonly #shots = new Map<string, Shot>();
  #making: Promise<void> | null = null;

  /** Tells `show` once there is an image of `page` of `file`, as `look` says, until the function given is called. */
  watch(file: Viewable, page: number, look: Look, show: (outcome: Outcome) => void): () => void {
    const { fit, retypes = [], whole = false } = look;
    const key = keyOf(file, page, look);
    const shot = this.#shots.get(key) ?? {
      file,
      fit,
      outcome: null,
      page,
      retypes,
      stopped: false,
      watchers: new Set(),
      whole,
    };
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
    const outcome = this.#shots.get(keyOf(file, page, { fit: thumbnail() }))?.outcome;
    return outcome && "url" in outcome ? outcome.url : undefined;
  }

  /** Resolves once no source is being read. */
  async idle(): Promise<void> {
    await this.#making;
  }

  /** Lets go of the images of all sources but those with these `ids`. */
  keep(ids: ReadonlySet<string>): void {
    for (const [key, shot] of this.#shots) {
      if (!ids.has(shot.file.id)) {
        this.#forgotten.add(shot.file.id);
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

  /** What to make next: the largest, as the editor waits for it, then more of the file that is `open`. */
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
    const opened: Document[] = [];
    async function make(shot: Shot): Promise<Blob> {
      const { fit, page, retypes, watchers, whole } = shot;
      shot.stopped = false;
      if (file.kind === "image") {
        return await shrink(file.blob, fit);
      }
      // A large one ends once nothing shows it, as the next waits for it.
      function report(): boolean {
        shot.stopped ||= watchers.size === 0;
        return !shot.stopped;
      }
      const job = fit > thumbnail() ? { report } : null;
      async function render(pdf: Document): Promise<Blob> {
        const from = await pdf.page({ index: page });
        return await (whole ? uncropped(from, fit, job) : renderPage(from, { fit }, job));
      }
      if (retypes.length > 0) {
        // In a copy of its own, as the others show the page as it is.
        const copy = await openSource(file);
        try {
          await retypeAll(copy, page, retypes);
          return await render(copy);
        } finally {
          await copy.close();
        }
      }
      opened[0] ??= await openSource(file);
      return await render(opened[0]);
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
    if ("why" in made && shot.stopped) {
      // It is made once wanted again.
      this.#trim();
      return;
    }
    if (this.#forgotten.has(shot.file.id)) {
      shot.outcome = { why: "The file was removed" };
    } else {
      shot.outcome = "why" in made ? made : { url: URL.createObjectURL(made.value) };
    }
    for (const show of shot.watchers) {
      show(shot.outcome);
    }
    this.#trim();
  }

  /** Drops what is not shown: what failed, to try it again, and the longest unseen first, down to what is `KEPT`. */
  #trim(): void {
    let pixels = 0;
    for (const shot of this.#shots.values()) {
      pixels += shot.outcome ? pixelsOf(shot) : 0;
    }
    for (const [key, shot] of this.#shots) {
      if (shot.watchers.size === 0 && (!(shot.outcome && "url" in shot.outcome) || pixels > KEPT)) {
        pixels -= shot.outcome ? pixelsOf(shot) : 0;
        this.#drop(key, shot);
      }
    }
  }
}

// One for the page, as the desk.
export const previews = new Previews();
