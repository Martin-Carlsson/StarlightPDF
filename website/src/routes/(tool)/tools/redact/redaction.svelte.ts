import type { ResizeBox } from "@ui-sdk/core";
import type { PdfInput } from "../../inputs.svelte.ts";
import type { Point } from "./geometry.ts";
import { readMarks } from "./pdf.ts";
import type { Boxes } from "./redactor.ts";

/** A box and where it is listed. */
export interface Placed {
  readonly box: Pick<ResizeBox, "height" | "width" | "x" | "y">;
  readonly id: string;
  /** Its number on its page, from 1. */
  readonly number: number;
  /** The page's index. */
  readonly page: number;
}

/** A redaction mark the file already has. */
export interface Mark extends Placed {
  /** The polygons it covers. */
  readonly areas: readonly (readonly Point[])[];
}

/** The boxes drawn on one PDF, in points from the top-left of each page as displayed. */
export class Redaction {
  /** Those the file already has, once read. */
  marks: readonly Mark[] = $state.raw([]);
  /** Whether some annotations cannot be read, so `marks` may lack some. */
  lacking = $state(false);
  /** The index of the page shown. */
  page = $state(0);
  selected: string | null = $state(null);
  /** The box to focus once shown. */
  wanted: string | null = $state(null);
  #pages: ReadonlyMap<number, Boxes> = $state.raw(new Map());
  #reading: Promise<void> | null = null;
  readonly all: readonly Placed[] = $derived(
    [...this.#pages]
      .toSorted(([page], [other]) => page - other)
      .flatMap(([page, boxes]) =>
        Object.entries(boxes).map(([id, box], index) => ({ box, id, number: index + 1, page })),
      ),
  );
  /** The boxes of the page shown. */
  readonly shown: Boxes = $derived(this.#pages.get(this.page) ?? {});

  /** Reads the marks of `input`, once. */
  read(input: PdfInput): void {
    this.#reading ??= readMarks(input).then(
      ({ marks, whole }) => {
        this.marks = marks;
        this.lacking = !whole;
      },
      () => {
        this.lacking = true;
      },
    );
  }

  /** Puts `boxes` on the page shown and focuses a new one. */
  update(boxes: Boxes): void {
    const added = Object.keys(boxes).find((id) => !(id in this.shown));
    this.#pages = new Map(this.#pages).set(this.page, boxes);
    if (added !== undefined) {
      this.wanted = added;
    }
  }

  /** Adds `box` to `page`, and focuses it if that is shown. */
  add(page: number, box: ResizeBox): void {
    const id = crypto.randomUUID();
    this.#pages = new Map(this.#pages).set(page, { ...this.#pages.get(page), [id]: box });
    if (page === this.page) {
      this.wanted = id;
    }
  }

  /** Shows and focuses a box. */
  show({ id, page }: Placed): void {
    this.page = page;
    this.wanted = id;
  }

  turnTo(page: number): void {
    this.page = page;
    this.selected = null;
  }

  remove(id: string): void {
    this.#pages = new Map(
      [...this.#pages].map(([page, boxes]) => [
        page,
        Object.fromEntries(Object.entries(boxes).filter(([other]) => other !== id)),
      ]),
    );
  }

  clear(): void {
    this.#pages = new Map();
  }
}
