import { announce } from "@ui-sdk/core";
import { createDialogController } from "@ui-sdk/svelte/dialog";
import type { Size } from "./library.ts";
import { pagesOf, type Viewable } from "./previews.ts";

/** A page to look at. */
export interface Leaf {
  /** Null for a blank page. */
  readonly file: Viewable | null;
  readonly name: string;
  /** Its index in `file`. */
  readonly page: number;
  /** Of a blank page. */
  readonly size?: Size;
  /** The clockwise quarter turns to show it with. */
  readonly turns?: number;
}

/** What the viewer shows: pages, one at a time. */
export class View {
  /** The index of the one shown. */
  at = $state(0);
  readonly #read: () => readonly Leaf[];
  readonly leaves: readonly Leaf[] = $derived.by(() => this.#read());

  constructor(read: () => readonly Leaf[], at: number) {
    this.#read = read;
    this.at = at;
  }

  /** Shows the page at `index`, or the nearest there is. */
  turnTo(index: number): void {
    this.at = Math.max(0, Math.min(index, this.leaves.length - 1));
    announce(`Page ${this.at + 1} of ${this.leaves.length}`);
  }
}

/** The dialog of parts/Viewer.svelte. */
export const viewDialog = createDialogController<View>();

/** Opens the viewer on the page `at` of what `read` gives, which may change meanwhile. */
export function view(read: () => readonly Leaf[], at: number): void {
  viewDialog.open({ payload: new View(read, at) });
}

/** Opens the viewer on the page `at` of `file`. */
export function viewFile(file: Viewable, at = 0): void {
  view(() => Array.from({ length: pagesOf(file) }, (_, page) => ({ file, name: file.name, page })), at);
}
