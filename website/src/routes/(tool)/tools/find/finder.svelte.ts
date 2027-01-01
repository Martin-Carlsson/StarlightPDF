// What is found in the files, and the text of their pages, which is read once and only when it is wanted. A page of a
// PDF never changes, so what is found stays right as pages move, turn, go and come back.
import type { Document, Page } from "starlightpdf";
import { desk } from "../../desk/desk.svelte.ts";
import type { DeskFile, PageRef } from "../../desk/file.ts";
import { openSource, type PdfSource } from "../../desk/source.ts";
import type { Job } from "../../job.svelte.ts";
import { plainly, showsWidthless, UNREAD, WIDTHLESS } from "../../library.ts";
import { hasGaps, type Match, matchesOf, type PageText, textOf, wantedBy } from "./text.ts";

/** In milliseconds: how often what is found shows while pages are read. */
const SHOWN = 250;

/** What the library tolerates without leaving text out, unless it is `UNREAD`: how a font looks (ISO 32000-2:2020, 9.6 to 9.8), and spare operators. */
const HARMLESS = /, 9\.(?:6|7\.[1-4]|8)(?!\d)|BT within|ET without|too many operands/u;
const UNTOLD = "a font does not tell what its characters are";

/** What the library left out of the text of `page`, at `index`, which it has just read; null if nothing. */
async function lostOf(pdf: Document, page: Page, index: number, dropped: number): Promise<string | null> {
  const warnings = await Array.fromAsync(pdf.warnings());
  // Past its limit it does not tell.
  const untold = (await pdf.droppedWarnings()) > dropped;
  const lost = warnings
    .filter(
      ({ clause, message, page: at }) =>
        at === index && (UNREAD.has(message) || !HARMLESS.test(`${clause} ${message}`)),
    )
    .map(({ message }) => message);
  if (lost.includes(WIDTHLESS) && (await showsWidthless(page))) {
    return WIDTHLESS;
  }
  return lost.find((message) => message !== WIDTHLESS) ?? (untold ? "it has more problems than are listed" : null);
}

/** The text of each page of a PDF read, by its index; if it cannot be read, why. */
type Texts = Map<number, PageText | string>;

/** A page with something found. */
export interface Found {
  readonly file: DeskFile;
  /** Of the page in its file. */
  readonly index: number;
  readonly page: PageRef;
  /** Where in `text`. */
  readonly matches: readonly Match[];
  readonly text: PageText;
}

/** A page of which text cannot be read, and why. */
interface Unreadable {
  readonly file: DeskFile;
  readonly index: number;
  readonly why: string;
}

class Finder {
  /** As typed. */
  query = $state("");
  /** Whether the user does not want the rest read, or it failed. */
  stopped = $state(false);
  /** A new object once more is known. */
  #texts: { readonly by: WeakMap<PdfSource, Texts> } = $state.raw({ by: new WeakMap() });
  #job: Job | null = null;
  #matches: { readonly by: WeakMap<PageText, readonly Match[]>; readonly wanted: string } = {
    by: new WeakMap(),
    wanted: "",
  };

  readonly wanted: string = $derived(wantedBy(this.query));
  readonly #pages = $derived(desk.open.flatMap((file) => file.pages.map((page, index) => ({ file, index, page }))));
  readonly found: readonly Found[] = $derived(
    this.wanted === ""
      ? []
      : this.#pages.flatMap(({ file, index, page }) => {
          const text = this.textOf(page);
          const matches = text === null || typeof text === "string" ? [] : this.#matchesOf(text);
          return text === null || typeof text === "string" || matches.length === 0
            ? []
            : [{ file, index, page, matches, text }];
        }),
  );
  /** Those of `found` on which the library redacts nothing. */
  readonly fixed: readonly Found[] = $derived(this.found.filter(({ text }) => text.lost === WIDTHLESS));
  readonly count: number = $derived(this.found.reduce((sum, { matches }) => sum + matches.length, 0));
  readonly files: readonly DeskFile[] = $derived([...new Set(this.found.map(({ file }) => file))]);
  /** The pages still to read. */
  readonly unread: readonly PageRef[] = $derived(
    this.#pages.map(({ page }) => page).filter((page) => page.source.kind === "pdf" && this.textOf(page) === null),
  );
  readonly unreadable: readonly Unreadable[] = $derived(
    this.#pages.flatMap(({ file, index, page }) => {
      const why = this.textOf(page);
      return typeof why === "string" ? [{ file, index, why }] : [];
    }),
  );
  /** The pages of which only some text can be read. */
  readonly gaps: readonly Unreadable[] = $derived(
    this.#pages.flatMap(({ file, index, page }) => {
      const text = this.textOf(page);
      return text !== null && typeof text !== "string" && hasGaps(text)
        ? [{ file, index, why: text.lost ?? UNTOLD }]
        : [];
    }),
  );
  /** Whether some text reads from right to left. */
  readonly mixed: boolean = $derived(
    this.#pages.some(({ page }) => {
      const text = this.textOf(page);
      return text !== null && typeof text !== "string" && text.mixed;
    }),
  );
  /** The pages that may show text but have none; a blank one shows nothing. */
  readonly textless: readonly { readonly file: DeskFile }[] = $derived(
    this.#pages.filter(({ page }) => {
      const text = this.textOf(page);
      return (
        page.source.kind === "image" ||
        (text !== null && typeof text !== "string" && text.shown === "" && !hasGaps(text))
      );
    }),
  );

  /** The text of `page`; as a string why it cannot be read, null if it was not yet. */
  textOf({ index, source }: PageRef): PageText | string | null {
    return source.kind === "pdf" ? (this.#texts.by.get(source)?.get(index) ?? null) : null;
  }

  #matchesOf(text: PageText): readonly Match[] {
    if (this.#matches.wanted !== this.wanted) {
      this.#matches = { by: new WeakMap(), wanted: this.wanted };
    }
    const matches = this.#matches.by.get(text) ?? matchesOf(text, this.wanted);
    this.#matches.by.set(text, matches);
    return matches;
  }

  /** Reads what is unread, as the job of the desk. */
  async read(): Promise<void> {
    this.stopped = false;
    await desk.run("Reading text", async (job) => {
      this.#job = job;
      try {
        await this.readPages(job, this.unread);
      } catch (error) {
        this.stopped = true;
        throw error;
      } finally {
        this.#job = null;
      }
    });
  }

  /** Gives up on what is being read. */
  leave(): void {
    this.#job?.cancel();
  }

  /** Reads the text of those of `pages` that were not read. */
  async readPages(job: Job, pages: readonly PageRef[]): Promise<void> {
    const wanted = new Map<PdfSource, Set<number>>();
    for (const page of pages) {
      const { index, source } = page;
      if (source.kind === "pdf" && this.textOf(page) === null) {
        wanted.set(source, (wanted.get(source) ?? new Set()).add(index));
      }
    }
    const total = [...wanted.values()].reduce((sum, { size }) => sum + size, 0);
    let done = 0;
    function next(): void {
      job.step(done, total);
      done += 1;
    }
    for (const [source, indexes] of wanted) {
      try {
        await this.#readSource(source, indexes, next);
      } catch (error) {
        // It is told of as a file that cannot be read any more.
        if (!desk.shut.has(source.id)) {
          throw error;
        }
      }
    }
  }

  /** Reads the pages `indexes` of `source`; `next` is called before each. */
  async #readSource(source: PdfSource, indexes: ReadonlySet<number>, next: () => void): Promise<void> {
    const { by } = this.#texts;
    const texts: Texts = by.get(source) ?? new Map();
    by.set(source, texts);
    const pdf = await openSource(source);
    let shown = performance.now();
    try {
      for (const index of indexes) {
        next();
        const dropped = await pdf.droppedWarnings();
        const text = await pdf
          .page({ index })
          .then(async (page) => textOf(page, async () => lostOf(pdf, page, index, dropped)))
          .catch(plainly);
        texts.set(index, text);
        if (performance.now() - shown > SHOWN) {
          this.#texts = { by };
          shown = performance.now();
        }
      }
    } finally {
      this.#texts = { by };
      await pdf.close();
    }
  }
}

export const finder = new Finder();
