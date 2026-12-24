// What PDFs have besides the content of their pages, read once a panel needs it.
import type { AnnotationKind } from "starlightpdf";
import { keysOf, openSource, type PdfSource } from "../desk/source.ts";
import { failedWith, plainly } from "../library.ts";

const ANNOTATIONS = /\/Annots\b/u;
/** A page's own actions (ISO 32000-2:2020, 12.6.3). */
const ACTIONS = /\/AA\b/u;
export const LINKS = "links";
const KINDS: Partial<Record<AnnotationKind, string>> = { Link: LINKS, Widget: "form fields" };
const OTHERS = "comments and other markings";

interface Found {
  /** Whether its pages have labels of their own (12.4.2). */
  readonly labelled: boolean;
  /** The names of what each page has. */
  readonly pages: readonly ReadonlySet<string>[];
  /** Whether the library makes no sheets of it without a loss. */
  readonly refused: boolean;
}

async function read(source: PdfSource): Promise<Found> {
  const pages: Set<string>[] = [];
  const pdf = await openSource(source);
  try {
    for (const index of source.sizes.keys()) {
      const page = await pdf.page({ index });
      const written = await pdf.object({ id: await page.id() });
      const names = new Set(ACTIONS.test(written) ? ["actions"] : []);
      if (ANNOTATIONS.test(written)) {
        for await (const annotation of page.annotations()) {
          const info = await annotation.info().catch(() => null);
          names.add((info && KINDS[info.kind]) ?? OTHERS);
        }
      }
      pages.push(names);
    }
    // It refuses before it makes the first sheet, after which this cancels.
    const refused = await pdf
      .impose(() => false)
      .then(
        async (sheets) => {
          await sheets.close();
          return false;
        },
        async (error: unknown) => failedWith(error, "LossRefused"),
      );
    const labelled = keysOf(await pdf.object({ id: await pdf.catalog() })).includes("PageLabels");
    return { labelled, pages, refused };
  } finally {
    await pdf.close();
  }
}

class Reader {
  /** Why each PDF that could not be read was not. */
  failed: ReadonlyMap<PdfSource, string> = $state.raw(new Map());
  readonly #found = new WeakMap<PdfSource, Found>();
  readonly #reading = new WeakSet<PdfSource>();
  /** Counts the changes of `#found`, which is not reactive. */
  #reads = $state(0);

  /** Undefined until it is read. */
  of(source: PdfSource): Found | undefined {
    return this.#reads >= 0 ? this.#found.get(source) : undefined;
  }

  async read(source: PdfSource): Promise<void> {
    if (this.#reading.has(source)) {
      return;
    }
    this.#reading.add(source);
    try {
      this.#found.set(source, await read(source));
      this.#reads += 1;
    } catch (error) {
      this.failed = new Map([...this.failed, [source, plainly(error)]]);
    } finally {
      this.#reading.delete(source);
    }
  }

  /** Forgets what did not go through, to try it again. */
  reset(): void {
    this.failed = new Map();
  }
}

export const reader = new Reader();
