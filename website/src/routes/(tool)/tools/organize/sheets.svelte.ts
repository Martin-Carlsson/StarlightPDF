import { toast } from "@ui-sdk/svelte/toast";
import type { PdfInput } from "../../inputs.svelte.ts";
import { displayedSize, openInput, renderPage, type Size } from "../../library.ts";

/** A thumbnail's longer side in pixels. */
const FIT = 320;
const FULL_TURN = 4;
/** ISO 216 A4 in points. */
const A4: Size = { height: 842, width: 595 };

/** One page of the result. */
export interface Sheet extends Size {
  readonly id: string;
  /** Its index in `input`. */
  readonly index: number;
  /** Null for a blank page. */
  readonly input: PdfInput | null;
  readonly name: string;
  /** The clockwise quarter turns added, 0 to 3. */
  readonly turns: number;
}

function thumbnailKey(input: PdfInput, index: number): string {
  return `${input.id} ${index}`;
}

/** The pages laid out, which of them are selected and their thumbnails. */
export class Sheets {
  all: readonly Sheet[] = $state.raw([]);
  selected: readonly string[] = $state.raw([]);
  readonly chosen = $derived(this.all.filter(({ id }) => this.selected.includes(id)));
  readonly ids = $derived(this.all.map(({ id }) => id));
  #inputs: readonly PdfInput[] = [];
  #laying = Promise.resolve();
  #made = 0;
  #rendering = Promise.resolve();
  #thumbnails: ReadonlyMap<string, string> = $state.raw(new Map());

  #id(): string {
    this.#made += 1;
    return String(this.#made);
  }

  /** The blob URL of the sheet's page, unturned, once rendered. */
  thumbnail({ index, input }: Sheet): string | undefined {
    return input === null ? undefined : this.#thumbnails.get(thumbnailKey(input, index));
  }

  /** Lays out the pages of new `inputs`, after the others, and takes away those of inputs gone. */
  follow(inputs: readonly PdfInput[]): void {
    const gone = this.#inputs.filter((input) => !inputs.includes(input));
    const added = inputs.filter((input) => !this.#inputs.includes(input));
    this.#inputs = inputs;
    if (gone.length > 0) {
      this.#keep(({ input }) => input === null || !gone.includes(input));
      for (const input of gone) {
        this.#revoke(input);
      }
    }
    for (const input of added) {
      this.#laying = this.#laying.then(async () => this.#layOut(input));
    }
  }

  async #layOut(input: PdfInput): Promise<void> {
    try {
      const pdf = await openInput(input);
      try {
        const sheets = await Array.fromAsync(
          { length: await pdf.pageCount() },
          async (_, index): Promise<Sheet> => ({
            ...(await displayedSize(pdf, await pdf.page({ index }))),
            id: this.#id(),
            index,
            input,
            name: `${input.name} page ${index + 1}`,
            turns: 0,
          }),
        );
        if (this.#inputs.includes(input)) {
          this.all = [...this.all, ...sheets];
          this.#rendering = this.#rendering.then(async () => this.#render(input, sheets.length));
        }
      } finally {
        await pdf.close();
      }
    } catch (error) {
      toast.error(`Cannot show the pages of ${input.name}`, { description: String(error) });
    }
  }

  /** Renders the thumbnails; a page that fails keeps an empty sheet. */
  async #render(input: PdfInput, count: number): Promise<void> {
    const pdf = await openInput(input);
    try {
      for (let index = 0; index < count && this.#inputs.includes(input); index += 1) {
        try {
          const image = await renderPage(await pdf.page({ index }), { fit: FIT });
          if (this.#inputs.includes(input)) {
            this.#thumbnails = new Map(this.#thumbnails).set(thumbnailKey(input, index), URL.createObjectURL(image));
          }
        } catch {
          // The page still moves and merges.
        }
      }
    } finally {
      await pdf.close();
    }
  }

  #revoke(input: PdfInput): void {
    const kept = new Map(this.#thumbnails);
    for (const [key, url] of this.#thumbnails) {
      if (key.startsWith(input.id)) {
        URL.revokeObjectURL(url);
        kept.delete(key);
      }
    }
    this.#thumbnails = kept;
  }

  /** Takes every sheet and thumbnail away. */
  clear(): void {
    this.follow([]);
  }

  #keep(keeps: (sheet: Sheet) => boolean): void {
    this.all = this.all.filter(keeps);
    this.selected = this.selected.filter((id) => this.ids.includes(id));
  }

  order(ids: readonly string[]): void {
    const sheets = new Map(this.all.map((sheet) => [sheet.id, sheet]));
    this.all = ids.map((id) => sheets.get(id)).filter((sheet) => sheet !== undefined);
  }

  remove(ids: readonly string[]): void {
    this.#keep(({ id }) => !ids.includes(id));
  }

  /** Turns the selected sheets clockwise by `quarters`. */
  turn(quarters: number): void {
    const { selected } = this;
    this.all = this.all.map((sheet) =>
      selected.includes(sheet.id) ? { ...sheet, turns: (sheet.turns + quarters + FULL_TURN) % FULL_TURN } : sheet,
    );
  }

  /** Puts a copy of each selected sheet after it. */
  duplicate(): void {
    const { selected } = this;
    this.all = this.all.flatMap((sheet) =>
      selected.includes(sheet.id) ? [sheet, { ...sheet, id: this.#id() }] : [sheet],
    );
  }

  /** Puts a blank sheet, as large as the one before it, after the selection, else at the end. */
  addBlank(): void {
    const before = this.chosen.at(-1) ?? this.all.at(-1);
    const { height, turns, width } = before ?? { ...A4, turns: 0 };
    const size = turns % 2 === 0 ? { height, width } : { height: width, width: height };
    const blank: Sheet = { ...size, id: this.#id(), index: 0, input: null, name: "Blank page", turns: 0 };
    this.all = this.all.toSpliced(before === undefined ? 0 : this.all.indexOf(before) + 1, 0, blank);
  }
}
