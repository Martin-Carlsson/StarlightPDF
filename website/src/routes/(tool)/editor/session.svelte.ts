// What the editor shows and what is put on pages while it is open, until that is applied; and its own undo.
import { announce, createUndoStack, type ResizeBox } from "@ui-sdk/core";
import { desk } from "../desk/desk.svelte.ts";
import { type DeskFile, type PageRef, pdfsOf, sizeOf } from "../desk/file.ts";
import { counted } from "../desk/names.ts";
import type { ImageSource, PdfSource } from "../desk/source.ts";
import type { Size } from "../library.ts";
import type { Boxes } from "./board.ts";
import {
  fitted,
  LEAST_CROP,
  type Point,
  sameBox,
  sameSize,
  shared,
  shifted,
  turnedBox,
  turnedPoint,
  widened,
} from "./geometry.ts";
import { type PageWork, readMarks, readSheets, type SourceMarks } from "./pdf.ts";

export type Mode = "crop" | "hand" | "redact";

/** A box to redact, where an `image` goes, or what the page is to show; in points from the top-left of the page as displayed. */
export interface Edit {
  /** A crop may start before the page does, where it has a crop already. */
  readonly box: Pick<ResizeBox, "height" | "width" | "x" | "y">;
  readonly id: string;
  readonly image: ImageSource | null;
  /** A page has at most one `crop`, with the same `id` always. */
  readonly kind: "box" | "crop" | "image";
  /** The `id` of its page. */
  readonly page: string;
  /** The clockwise quarter turns of the image, 0 to 3. */
  readonly turns: number;
}

/** An edit and where it is listed. */
export interface Listed extends Edit {
  readonly file: DeskFile;
  /** The page's index. */
  readonly index: number;
  /** What it is called on its page. */
  readonly name: string;
  readonly ref: PageRef;
}

/** A redaction mark a file already has. */
export interface Mark {
  /** The polygons it covers. */
  readonly areas: readonly (readonly Point[])[];
  readonly file: DeskFile;
  readonly id: string;
  /** The page's index. */
  readonly index: number;
  /** Whether it stays as it is. */
  readonly left: boolean;
  /** Its number on its page, from 1. */
  readonly number: number;
  /** The `id` of its page. */
  readonly page: string;
  /** Whether it stays, but is made anew, as something else on its page goes: the library reads and writes no more of one. */
  readonly pared: boolean;
}

/** What undo goes back to, and what the last change was. */
interface Moment {
  /** The `id` of the page that changed. */
  readonly at: string;
  readonly edits: readonly Edit[];
  readonly files: readonly DeskFile[];
  readonly left: ReadonlySet<string>;
  readonly note: string;
  /** How often pages were turned or deleted. */
  readonly paged: number;
}

const STEPS = 100;
const FULL_TURN = 4;
/** In points: how far what would be over another goes, right and down. */
const BESIDE = 12;

/** The marks of `source`, which never change, read once. */
const read = new WeakMap<PdfSource, Promise<SourceMarks>>();

async function marksOf(source: PdfSource): Promise<SourceMarks> {
  const found = read.get(source) ?? readMarks(source).catch(() => ({ marks: [], whole: false }));
  read.set(source, found);
  return await found;
}

/** The marks of a page, numbered in one PDF only: once that is remade, a number may be another's. */
function idOf({ id, source }: PageRef, number: number): string {
  return `${id} ${source.id} ${number}`;
}

/** The sizes of the pages of `source` without their crops, as `readSheets`, read once. */
const measured = new WeakMap<PdfSource, Promise<readonly Edit["box"][]>>();

async function sheetsOf(source: PdfSource): Promise<readonly Edit["box"][]> {
  const found = measured.get(source) ?? readSheets(source).catch(() => []);
  measured.set(source, found);
  return await found;
}

function cropId(page: string): string {
  return `crop ${page}`;
}

/** All that `ref` shows now. */
function shownOf(ref: PageRef): Edit["box"] {
  return { ...sizeOf(ref), x: 0, y: 0 };
}

/** `edits` with `box` as what `ref` is to show, or without if it does already. */
function withCrop(edits: readonly Edit[], ref: PageRef, box: Edit["box"]): Edit[] {
  const id = cropId(ref.id);
  const others = edits.filter((edit) => edit.id !== id);
  return sameBox(box, shownOf(ref))
    ? others
    : [...others, { box, id, image: null, kind: "crop", page: ref.id, turns: 0 }];
}

/** What becomes of a mark, in words. */
export function fateOf({ left, pared }: Mark): string {
  return left ? (pared ? "Keeps only its place, colour, author and comment" : "Stays as it is") : "Already in file";
}

export class Session {
  /** The `id` of the page shown. */
  page: string = $state("");
  mode: Mode = $state("hand");
  /** In the order they were made. */
  edits: readonly Edit[] = $state.raw([]);
  /** The `id`s of the marks that stay as they are. */
  left: ReadonlySet<string> = $state.raw(new Set());
  /** The edit selected, by `id`. */
  selected: string | null = $state(null);
  /** The mark pointed out, by `id`. */
  marked: string | null = $state(null);
  /** The edit to focus once shown. */
  wanted: string | null = $state(null);
  /** Whether the edits are being applied. */
  applying = $state(false);
  /** What just happened, for all to see. */
  said = $state("");
  /** The `id` of the page it opened on. */
  readonly start: string;
  /** By source. */
  #marks: ReadonlyMap<PdfSource, SourceMarks> = $state.raw(new Map());
  /** By source, as `readSheets`. */
  #sheets: ReadonlyMap<PdfSource, readonly Edit["box"][]> = $state.raw(new Map());
  #moment: Moment;
  readonly #stack: ReturnType<typeof createUndoStack<Moment>>;
  /** Counts the changes of `#stack`, which is not reactive. */
  #steps = $state(0);

  readonly file: DeskFile | undefined = $derived(desk.fileWith(this.page));
  readonly index: number = $derived(this.file?.pages.findIndex(({ id }) => id === this.page) ?? 0);
  readonly ref: PageRef | undefined = $derived(this.file?.pages[this.index]);
  /** The edits, in the order of the files. */
  readonly listed: readonly Listed[] = $derived.by(() => {
    const byPage = Map.groupBy(this.edits, ({ page }) => page);
    return desk.files.flatMap((file) =>
      file.pages.flatMap((ref, index) => {
        const {
          box: boxes = [],
          crop: crops = [],
          image: images = [],
        } = Object.groupBy(byPage.get(ref.id) ?? [], ({ kind }) => kind);
        return [
          ...boxes.map((edit, at) => ({ ...edit, file, index, name: `Box ${at + 1}`, ref })),
          ...images.map((edit, at) => ({ ...edit, file, index, name: `Image ${at + 1}`, ref })),
          ...crops.map((edit) => ({ ...edit, file, index, name: "Crop", ref })),
        ];
      }),
    );
  });
  /** What is put on the page shown, the boxes over the images, as they are applied. */
  readonly shown: readonly Listed[] = $derived.by(() => {
    const here = this.listed.filter(({ page }) => page === this.page);
    return [...here.filter(({ kind }) => kind === "image"), ...here.filter(({ kind }) => kind === "box")];
  });
  /** How the page shown is to be cropped, if it is. */
  readonly crop: Listed | undefined = $derived(
    this.listed.find(({ kind, page }) => kind === "crop" && page === this.page),
  );
  /** All that the page shown could show, while the user crops; null until that is known. */
  readonly sheet: Edit["box"] | null = $derived(
    this.mode === "crop" && this.ref ? (this.sheetOf(this.ref) ?? null) : null,
  );
  /** What can be moved, by `id`; of `sheet` if there is one, else of the page. */
  readonly boxes: Boxes = $derived.by(() => {
    const { crop, mode, ref, sheet } = this;
    if (mode !== "crop") {
      return Object.fromEntries(this.shown.map(({ box, id }) => [id, box]));
    }
    return ref && sheet ? { [cropId(ref.id)]: shifted(crop?.box ?? shownOf(ref), { x: -sheet.x, y: -sheet.y }) } : {};
  });
  readonly chosen: Listed | undefined = $derived(
    this.mode === "crop" ? this.crop : this.shown.find(({ id }) => id === this.selected),
  );
  /** The PDFs whose pages are to be measured without their crops. */
  readonly unmeasured: readonly PdfSource[] = $derived(
    [
      ...new Set(
        desk.files
          .filter(
            (file) =>
              (file === this.file && this.mode === "crop") ||
              this.listed.some((edit) => edit.file === file && edit.kind === "crop"),
          )
          .flatMap(pdfsOf),
      ),
    ].filter((source) => !this.#sheets.has(source)),
  );
  /** The files whose marks go too: those with a box, and the one shown while the user redacts. */
  readonly #redacted: readonly DeskFile[] = $derived(
    desk.files.filter(
      (file) =>
        (file === this.file && this.mode === "redact") ||
        this.listed.some((edit) => edit.file === file && edit.kind === "box"),
    ),
  );
  /** The PDFs whose marks are to be read. */
  readonly unread: readonly PdfSource[] = $derived(
    [...new Set(this.#redacted.flatMap(pdfsOf))].filter((source) => !this.#marks.has(source)),
  );
  /** The marks that the files have, those left out too. */
  readonly marks: readonly Mark[] = $derived(this.#redacted.flatMap((file) => this.#marksIn(file)));
  /** The files with annotations that cannot be read, so that `marks` may lack some. */
  readonly #lacking: readonly DeskFile[] = $derived(
    this.#redacted.filter((file) => pdfsOf(file).some((source) => this.#marks.get(source)?.whole === false)),
  );
  readonly lacking: boolean = $derived(this.#lacking.length > 0);
  /** What Apply works on. */
  readonly due: readonly DeskFile[] = $derived(
    desk.files.filter(
      (file) =>
        this.listed.some((edit) => edit.file === file) ||
        this.marks.some((mark) => mark.file === file && !mark.left) ||
        this.#lacking.includes(file),
    ),
  );

  constructor(page: string, mode: Mode) {
    this.page = page;
    this.start = page;
    this.mode = mode;
    this.#moment = { at: page, edits: [], files: desk.files, left: new Set(), note: "", paged: 0 };
    this.#stack = createUndoStack(this.#moment, { limit: STEPS });
  }

  /** Reads the marks of `source`. */
  async read(source: PdfSource): Promise<void> {
    const found = await marksOf(source);
    this.#marks = new Map([...this.#marks, [source, found]]);
  }

  /** Measures the pages of `source` without their crops. */
  async measure(source: PdfSource): Promise<void> {
    const found = await sheetsOf(source);
    this.#sheets = new Map([...this.#sheets, [source, found]]);
  }

  /** All that `ref` could show without its crop, from the top-left of what it shows now; undefined until that is known. */
  sheetOf(ref: PageRef): Edit["box"] | undefined {
    const { index, source, turns } = ref;
    if (source.kind !== "pdf") {
      return shownOf(ref);
    }
    const sheets = this.#sheets.get(source);
    const size: Size = source.sizes[index] ?? { height: 1, width: 1 };
    return sheets && turnedBox(sheets[index] ?? { ...size, x: 0, y: 0 }, size, turns);
  }

  /** Whether `edit` is a crop to all there is. */
  isWhole({ box, ref }: Listed): boolean {
    const sheet = this.sheetOf(ref);
    return sheet !== undefined && sameBox(box, sheet);
  }

  /** Whether nothing of `edit` shows once its page is cropped. */
  isHidden({ box, kind, page }: Edit): boolean {
    const crop = this.edits.find(({ id }) => id === cropId(page));
    return kind !== "crop" && crop !== undefined && shared(box, crop.box) === null;
  }

  /** Takes up another tool. */
  use(mode: Mode): void {
    if (mode !== this.mode && (mode === "crop" || this.mode === "crop")) {
      this.selected = null;
    }
    this.mode = mode;
  }

  /** Takes up the tool that `kind` takes. */
  #takeUpFor(kind: Edit["kind"]): void {
    if ((kind === "crop") !== (this.mode === "crop")) {
      this.use(kind === "crop" ? "crop" : "hand");
    }
  }

  #marksIn(file: DeskFile): Mark[] {
    return file.pages.flatMap((ref, index) => {
      const { id: page, index: from, source, turns } = ref;
      const size: Size = source.sizes[from] ?? { height: 1, width: 1 };
      const found = source.kind === "pdf" ? (this.#marks.get(source)?.marks ?? []) : [];
      const here = found.filter((mark) => mark.index === from);
      const goes =
        here.some(({ number }) => !this.left.has(idOf(ref, number))) ||
        this.edits.some((edit) => edit.page === page && edit.kind === "box");
      return here.map(({ areas, number }) => {
        const id = idOf(ref, number);
        const left = this.left.has(id);
        return {
          areas: areas.map((area) => area.map((point) => turnedPoint(point, size, turns))),
          file,
          id,
          index,
          left,
          number,
          page,
          pared: left && goes,
        };
      });
    });
  }

  /** What goes from `file`, by page. */
  redactionsIn(file: DeskFile): PageWork[] {
    const lacking = this.#lacking.includes(file);
    return file.pages.flatMap(({ id }, index) => {
      const boxes = this.listed.filter(({ kind, page }) => page === id && kind === "box");
      const marks = this.marks.filter(({ page }) => page === id);
      const left = new Set(marks.filter((mark) => mark.left).map(({ number }) => number));
      const some = boxes.length > 0 || marks.length > left.size || (lacking && left.size === 0);
      return some ? [{ boxes, index, left }] : [];
    });
  }

  // Undo

  get canUndo(): boolean {
    return this.#steps >= 0 && this.#stack.canUndo();
  }

  get canRedo(): boolean {
    return this.#steps >= 0 && this.#stack.canRedo();
  }

  /** Whether pages were turned or deleted, and still are. */
  get paged(): boolean {
    return this.#steps >= 0 && this.#moment.paged > 0;
  }

  /** Makes what there is now one step of undo; those of one `group` in a row are one. */
  #record(note: string, { at = this.page, group, paged = 0 }: { at?: string; group?: string; paged?: number } = {}) {
    const { edits, left } = this;
    this.#moment = { at, edits, files: desk.files, left, note, paged: this.#moment.paged + paged };
    this.#stack.record(this.#moment, group === undefined ? {} : { group });
    this.#steps += 1;
    this.said = "";
  }

  /** Takes note of a change of the files that is not its own, like one that opened meanwhile, as undo there counts it. */
  follow(): void {
    if (desk.files !== this.#moment.files) {
      this.#record(desk.note);
    }
  }

  undo(): void {
    if (this.canUndo) {
      const { files } = desk;
      const { at, note } = this.#moment;
      this.#go(
        () => this.#stack.undo(),
        () => desk.undo(),
      );
      this.#settle(at, files);
      this.said = `Undone: ${note}`;
    }
  }

  redo(): void {
    if (this.canRedo) {
      const { files } = desk;
      this.#go(
        () => this.#stack.redo(),
        () => desk.redo(),
      );
      this.#settle(this.#moment.at, files);
      this.said = `Redone: ${this.#moment.note}`;
    }
  }

  /** Goes one step, and with `goFiles` one of the files if they changed by it. */
  #go(step: () => Moment | undefined, goFiles: () => void): void {
    let next = step();
    if (next && next.files !== desk.files) {
      const { files } = desk;
      goFiles();
      // Changes of the files that are one step there are one here.
      while (next && desk.files !== files && next.files !== desk.files) {
        this.#moment = next;
        next = step();
      }
    }
    this.#moment = next ?? this.#moment;
    this.edits = this.#moment.edits;
    this.left = this.#moment.left;
    this.#steps += 1;
  }

  /** Shows the page `id`, or if it is gone, the one now where it was in `files`, or else one that is there. */
  #settle(id: string, files: readonly DeskFile[]): void {
    const was = files.find((file) => file.pages.some((page) => page.id === id));
    const pages = desk.files.find((file) => file.id === was?.id)?.pages ?? [];
    const there = pages[was?.pages.findIndex((page) => page.id === id) ?? 0] ?? pages.at(-1);
    const found = [id, there?.id ?? "", this.page].find((page) => desk.fileWith(page)) ?? desk.pages[0]?.id;
    if (found !== undefined && found !== this.page) {
      this.show(found);
    }
    this.selected = this.edits.some((edit) => edit.id === this.selected) ? this.selected : null;
    this.marked = null;
  }

  // Pages

  /** Shows the page at `index` of the file shown, or the nearest there is. */
  turnTo(index: number): void {
    const pages = this.file?.pages ?? [];
    const next = pages[Math.max(0, Math.min(index, pages.length - 1))];
    if (next && next.id !== this.page) {
      this.show(next.id);
    }
  }

  /** Shows the page `id`. */
  show(id: string): void {
    const { file } = this;
    this.page = id;
    this.selected = null;
    this.marked = null;
    this.said = "";
    const place = `Page ${this.index + 1} of ${this.file?.pages.length}`;
    announce(file === this.file ? place : `${this.file?.name}, ${place}`);
  }

  /** Has the action `act` of the files, which is on what is selected there, work on the page shown alone. */
  #onPage(act: () => void): void {
    const { selected } = desk;
    desk.select([this.page]);
    act();
    desk.selected = selected.filter((id) => desk.fileWith(id));
  }

  /** Turns the page shown clockwise by `quarters`, with what is on it. */
  turn(quarters: number): void {
    const { page, ref } = this;
    if (ref) {
      const size = sizeOf(ref);
      this.#onPage(() => desk.turn(quarters));
      this.edits = this.edits.map((edit) =>
        edit.page === page
          ? {
              ...edit,
              box: turnedBox(edit.box, size, quarters),
              turns: (edit.turns + quarters + FULL_TURN) % FULL_TURN,
            }
          : edit,
      );
      this.#record("page rotated", { paged: 1 });
    }
  }

  /** Deletes the page shown, with what is on it, and shows the next; gives whether its file has another. */
  deletePage(): boolean {
    const { file, index, page } = this;
    this.#onPage(() => desk.remove());
    this.edits = this.edits.filter((edit) => edit.page !== page);
    this.#record("page deleted", { at: page, paged: 1 });
    const left = desk.files.find(({ id }) => id === file?.id)?.pages ?? [];
    const next = left[index] ?? left.at(-1);
    if (next) {
      this.show(next.id);
    }
    return next !== undefined;
  }

  // Edits

  /** Shows and focuses an edit. */
  reveal({ id, kind, page }: Edit): void {
    if (page !== this.page) {
      this.show(page);
    }
    this.#takeUpFor(kind);
    this.marked = null;
    this.wanted = id;
  }

  /** Shows and points out a mark. */
  point({ id, index, number, page }: Mark): void {
    if (page !== this.page) {
      this.show(page);
    }
    this.#takeUpFor("box");
    this.selected = null;
    this.marked = id;
    announce(`Page ${index + 1}, mark ${number}`);
  }

  #nameOf(id: string): string {
    return this.edits.find((edit) => edit.id === id)?.kind ?? "box";
  }

  /** Takes `boxes` as those of the page shown; changes `typed` by keys in a row are one step. */
  update(boxes: Boxes, typed: boolean): void {
    const { ref, sheet } = this;
    if (this.mode === "crop") {
      const box = ref && boxes[cropId(ref.id)];
      if (box && sheet) {
        this.#cropTo(ref, shifted(box, sheet), typed);
      }
      return;
    }
    const known = new Map(this.edits.map((edit) => [edit.id, edit]));
    const [changed] = Object.entries(boxes).filter(([key, now]) => known.get(key)?.box !== now);
    if (!changed) {
      return;
    }
    const [id, box] = changed;
    const before = known.get(id);
    if (!before) {
      this.edits = [...this.edits, { box, id, image: null, kind: "box", page: this.page, turns: 0 }];
      this.#record("box added");
      return;
    }
    this.edits = this.edits.map((edit) => (edit.id === id ? { ...edit, box } : edit));
    this.#record(`${this.#nameOf(id)} ${sameSize(before.box, box) ? "moved" : "resized"}`, typed ? { group: id } : {});
  }

  #cropTo(ref: PageRef, box: Edit["box"], typed: boolean): void {
    if (!sameBox(box, this.crop?.box ?? shownOf(ref))) {
      this.edits = withCrop(this.edits, ref, box);
      this.#record("crop changed", typed ? { group: cropId(ref.id) } : {});
    }
  }

  /** Has the page shown show all there is. */
  showWhole(): void {
    if (this.ref && this.sheet) {
      this.#cropTo(this.ref, this.sheet, false);
    }
  }

  /** `box` on the page `ref`, further right and down as long as something is exactly there. */
  #beside(box: Edit["box"], ref: PageRef): Edit["box"] {
    const there = this.edits.filter(({ kind, page }) => page === ref.id && kind !== "crop").map((edit) => edit.box);
    const places = there.reduce<Edit["box"][]>(
      ([last = box, ...others]) => [
        fitted({ ...last, x: last.x + BESIDE, y: last.y + BESIDE }, sizeOf(ref)),
        last,
        ...others,
      ],
      [box],
    );
    return places.findLast((place) => there.every((other) => !sameBox(other, place))) ?? box;
  }

  /** Adds an edit to `page`, unless it is gone, and focuses it if that is shown. */
  add(page: string, box: Edit["box"], image: ImageSource | null = null, turns = 0): void {
    const ref = desk.fileWith(page)?.pages.find(({ id }) => id === page);
    if (ref) {
      const id = crypto.randomUUID();
      this.edits = [
        ...this.edits,
        { box: this.#beside(box, ref), id, image, kind: image ? "image" : "box", page, turns },
      ];
      if (page === this.page) {
        this.wanted = id;
      }
      this.#record(image ? "image added" : "box added", { at: page });
    }
  }

  duplicate({ box, image, page, turns }: Edit): void {
    this.add(page, box, image, turns);
  }

  /** Crops `ref` as `edit` does its page: to all there is, or to the same place on it, whatever each shows now. */
  #cropLike(edit: Listed, ref: PageRef): void {
    const [from, to] = [this.sheetOf(edit.ref), this.sheetOf(ref)];
    if (from && to) {
      const alike = fitted(shifted(edit.box, { x: -from.x, y: -from.y }), to);
      const place = widened(alike, { least: LEAST_CROP, size: to });
      this.edits = withCrop(this.edits, ref, this.isWhole(edit) ? to : shifted(place, to));
    }
  }

  /** Crops the pages `ids` as `edit` does its own; gives how many of them that changes. */
  #repeatCrop(edit: Listed, pages: readonly PageRef[]): number {
    const before = new Map(this.edits.map((other) => [other.id, other.box]));
    for (const ref of pages) {
      this.#cropLike(edit, ref);
    }
    const after = new Map(this.edits.map((other) => [other.id, other.box]));
    return pages.filter((ref) => {
      const [was, now] = [before, after].map((boxes) => boxes.get(cropId(ref.id)) ?? shownOf(ref));
      return was && now && !sameBox(was, now);
    }).length;
  }

  /** Puts a copy of `edit` in the same place on each other of the pages `ids` that lacks one. */
  repeat(edit: Listed, ids: readonly string[]): void {
    const pages = edit.file.pages.filter(({ id }) => id !== edit.page && ids.includes(id));
    const count = edit.kind === "crop" ? this.#repeatCrop(edit, pages) : this.#copyTo(edit, pages);
    if (count > 0) {
      this.#record(`${edit.kind} repeated on ${counted(count, "page")}`);
    }
    this.said = count > 0 ? `Repeated on ${counted(count, "page")}` : "Already on those pages";
  }

  /** Puts a copy of `edit` on each of `pages` that lacks one; gives how many. */
  #copyTo({ box, image, kind, turns }: Edit, pages: readonly PageRef[]): number {
    const made = pages.flatMap((ref) => {
      const fit = fitted(box, sizeOf(ref));
      const there = this.edits.some(
        (other) =>
          other.page === ref.id &&
          other.kind === kind &&
          other.image === image &&
          other.turns === turns &&
          sameBox(other.box, fit),
      );
      return there ? [] : [{ box: fit, id: crypto.randomUUID(), image, kind, page: ref.id, turns }];
    });
    this.edits = [...this.edits, ...made];
    return made.length;
  }

  remove(id: string): void {
    const edit = this.edits.find((other) => other.id === id);
    if (edit) {
      const name = this.#nameOf(id);
      this.edits = this.edits.filter((other) => other !== edit);
      this.selected = this.selected === id ? null : this.selected;
      this.#record(`${name} removed`, { at: edit.page });
    }
  }

  clear(): void {
    this.edits = [];
    this.selected = null;
    this.#record("edits cleared");
  }

  /** Has the mark stay as it is, or go with the others. */
  leaveOut({ id, page }: Mark, left: boolean): void {
    this.left = new Set(left ? [...this.left, id] : [...this.left].filter((other) => other !== id));
    this.#record(left ? "mark left out" : "mark included", { at: page });
  }

  /**
   * Forgets `edits`, which are now in the files, and finds the marks that stay again: `before` are the pages applied, by
   * `id`, and `redacted` those that something went from. Undo brings all back.
   */
  settle(edits: readonly Edit[], before: ReadonlyMap<string, PageRef>, redacted: ReadonlySet<string>): void {
    const left = new Set(this.left);
    for (const now of desk.pages) {
      const was = before.get(now.id);
      const { marks = [] } = (was?.source.kind === "pdf" && this.#marks.get(was.source)) || {};
      const stay = marks.filter(({ index, number }) => was && index === was.index && left.has(idOf(was, number)));
      for (const [place, { number }] of stay.entries()) {
        // Where something went, they are the only ones left.
        left.add(idOf(now, redacted.has(now.id) ? place + 1 : number));
      }
    }
    this.edits = this.edits.filter(({ id }) => edits.every((edit) => edit.id !== id));
    this.left = left;
    this.selected = null;
    this.#record("edits applied");
  }
}
