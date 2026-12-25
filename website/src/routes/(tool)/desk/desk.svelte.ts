// What is on the desk, what is selected, and every change to it. Files are immutable (file.ts); each change is one step
// of undo.
import { createUndoStack } from "@ui-sdk/core";
import { formatFileSize } from "@ui-sdk/svelte/file-input";
import { toast } from "@ui-sdk/svelte/toast";
import { Cancelled, Job } from "../job.svelte.ts";
import { failedWith, plainly } from "../library.ts";
import { askPassword } from "../password.ts";
import { previews } from "../previews.ts";
import { zip } from "../zip.ts";
import { build } from "./build.ts";
import type { Drop } from "./drop.ts";
import {
  copiesOf,
  copyOf,
  type DeskFile,
  fileOf,
  locked,
  type PageRef,
  pagesOf,
  partOf,
  pdfName,
  sizeOf,
  sourcesOf,
  turned,
  withOwnBookmarks,
  withOwnPages,
} from "./file.ts";
import { counted, distinct } from "./names.ts";
import type { Paper } from "./place.ts";
import { saveAs } from "./save.ts";
import { unsealed } from "./seal.ts";
import {
  blank,
  isImage,
  openSource,
  opensWith,
  type PdfSource,
  readImage,
  readPdf,
  recall,
  type Source,
  unopened,
} from "./source.ts";
import { type Typed, unpackAllTyped } from "./stored.ts";

const STEPS = 100;

/** The desk after a change, and what the change was. */
interface Step {
  readonly files: readonly DeskFile[];
  /** The ids of the pages it made or moved. */
  readonly made?: readonly string[];
  readonly note: string;
}

/** Something that feel/ makes heard, felt and seen. */
export type Happening =
  /** A step undone or done again. */
  | "back"
  | "copy"
  | "cut"
  | "delete"
  | "done"
  /** Something dropped by hand. */
  | "drop"
  | "error"
  /** Something put there by a key or a menu. */
  | "land"
  | "staple"
  | "turn"
  | "unlock";

/** Where pages go: before a page of a file, or at its end. */
export interface Place {
  /** The page's id. */
  readonly before: string | null;
  /** The file's id. */
  readonly file: string;
}

/** Where pages were cut from. */
interface Gap {
  /** The page there that they were before. */
  readonly before: string | null;
  readonly file: DeskFile;
  /** The desk without them. */
  readonly files: readonly DeskFile[];
  readonly index: number;
  /** The page that has the focus while the user has not moved it. */
  readonly near: string | undefined;
}

/** What came of files added together. */
interface Added {
  /** The ids of the new files. */
  readonly files: readonly string[];
  readonly group: string;
  /** The file made of several images, and of how many. */
  readonly images: { readonly count: number; readonly file: string } | null;
  /** How many pages went into files there, by their ids. */
  readonly into: ReadonlyMap<string, number>;
  /** The step they came with: after another, or undo, what comes next is counted anew. */
  readonly step: Step | null;
}

/** Why a source cannot be read: it needs its password again, or it does not open. */
export type Shut = "password" | "unreadable";

const LIST = new Intl.ListFormat("en");
/** How many of the files that did not open are named. */
const NAMED = 3;
/** The name of a file merged, until it is given one. */
export const MERGED = "merged.pdf";
const NO_PASSWORD = "Enter the file's password first";
const FIRST: Step = { files: [], note: "" };
const NONE_ADDED: Added = { files: [], group: "", images: null, into: new Map(), step: null };

/** `pages` with each of `ids` one place earlier, or later if `by` is 1; those at the end stay. */
function shifted(pages: readonly PageRef[], ids: ReadonlySet<string>, by: -1 | 1): PageRef[] {
  const moved = by === 1 ? pages.toReversed() : [...pages];
  for (const [index, page] of moved.entries()) {
    const before = moved[index - 1];
    if (before !== undefined && ids.has(page.id) && !ids.has(before.id)) {
      moved.splice(index - 1, 2, page, before);
    }
  }
  return by === 1 ? moved.reverse() : moved;
}

/** `files` with the pages of `added`, and their bookmarks, at `place`; as they are if it is gone. */
function insert(
  files: readonly DeskFile[],
  added: Pick<DeskFile, "bookmarks" | "pages">,
  { before, file }: Place,
): DeskFile[] {
  return files.map((into) => {
    if (into.id !== file) {
      return into;
    }
    const index = into.pages.findIndex(({ id }) => id === before);
    return {
      ...into,
      bookmarks: [...into.bookmarks, ...added.bookmarks],
      pages: into.pages.toSpliced(index === -1 ? into.pages.length : index, 0, ...added.pages),
    };
  });
}

function idsOf(pages: readonly PageRef[]): string[] {
  return pages.map(({ id }) => id);
}

/** The name of the file `id` in `files`. */
function nameIn(files: readonly DeskFile[], id: string): string {
  return files.find((file) => file.id === id)?.name ?? "";
}

/** What was `added` to `files`, as text. */
function addedTo(files: readonly DeskFile[], { files: added, images, into }: Added): string {
  const told = [...into].map(([id, count]) => `${counted(count, "page")} added to ${nameIn(files, id)}`);
  if (images) {
    told.push(`${images.count} images made into ${nameIn(files, images.file)}`);
  }
  const [only = "", ...others] = added.filter((id) => id !== images?.file);
  if (only !== "") {
    const alone = told.length + others.length === 0;
    told.push(`${alone ? nameIn(files, only) : counted(others.length + 1, "file")} added`);
  }
  return told.join(", ");
}

function sameContent(one: DeskFile, other: DeskFile): boolean {
  return (
    one.pages === other.pages &&
    one.info === other.info &&
    one.bookmarks === other.bookmarks &&
    one.unlocked === other.unlocked
  );
}

/** Whether `files` are as `others`, typed anew or not. */
function unchanged(files: readonly DeskFile[], others: readonly DeskFile[]): boolean {
  return (
    files.length === others.length &&
    files.every((file, index) => {
      const other = others[index];
      return (
        other?.id === file.id &&
        other.name === file.name &&
        sameContent({ ...file, info: other.info }, other) &&
        typedIn(file) === typedIn(other)
      );
    })
  );
}

/** The information typed in, in whatever order, as text. */
function typedIn({ info }: DeskFile): string {
  return JSON.stringify(Object.entries(info).toSorted());
}

class Desk {
  files: readonly DeskFile[] = $state.raw([]);
  /** The one job that may run. */
  job: Job | null = $state.raw(null);
  /** What the strips show as starting at a page, by its id: a cut that a panel would make. */
  marks: ReadonlyMap<string, string> = $state.raw(new Map());
  /** The ids of the pages that such a cut leaves out. */
  leftOut: ReadonlySet<string> = $state.raw(new Set());
  /** How many matches of what Find looks for each page has, by its id. */
  found: ReadonlyMap<string, number> = $state.raw(new Map());
  #note = $state("");
  /** How often `note` was set. */
  notes = $state(0);
  /** A new object each time something happens, set before the desk changes by it. */
  happened: { readonly kind: Happening } | null = $state.raw(null);
  /** Called before the files become `files`. */
  changing: ((files: readonly DeskFile[]) => void) | null = null;
  /** The files still to open, in order. */
  opening: readonly { readonly files: readonly File[]; readonly name: string }[] = $state.raw([]);
  /** The ids of the selected pages, in no order. */
  selected: readonly string[] = $state.raw([]);
  /** How many rows of pages the trays show, by the id of the file; one if not there. No step of undo. */
  rows: ReadonlyMap<string, number> = $state.raw(new Map());
  /** The sources that cannot be read now, by their ids. */
  shut: ReadonlyMap<string, Shut> = $state.raw(new Map());
  /** Whether a password is asked for. */
  asking = $state(false);
  /** Where files dragged over the page would go among pages; null while there are none. */
  over: { readonly drop: Drop | null } | null = $state.raw(null);
  /** The page to bring into view after a change, and whether it gets the focus. A new object each time. */
  made: { readonly focus: boolean; readonly page: string } | null = $state.raw(null);
  /** The id of the file whose name is to be typed now. */
  naming: string | null = $state(null);
  /** The id of the page focused last, where a paste goes with nothing selected. */
  at: string | null = null;
  #added = NONE_ADDED;
  /** Changes when the user gives up on the files still to open. */
  #batch = {};
  #running = Promise.resolve();
  /** The pages kept, as a file. */
  #clip: DeskFile | null = $state.raw(null);
  #gap: Gap | null = null;
  #queue = Promise.resolve();
  /** Those that did not open, until they are told of together. */
  #refused: readonly { readonly name: string; readonly why: string }[] = [];
  /** The notes of the steps undone, the next to do again last. */
  #undone: readonly string[] = [];
  readonly #stack = createUndoStack<Step>(FIRST, { groupDelay: Number.MAX_SAFE_INTEGER, limit: STEPS });
  /** The group that the next change may join, and the step before it. */
  #group: { readonly before: Step; readonly name: string } | null = null;
  /** Counts the changes of `#stack`, which is not reactive. */
  #steps = $state(0);
  #step = FIRST;

  readonly selection: ReadonlySet<string> = $derived(new Set(this.selected));
  /** The files that can be read. The others can only be moved whole, renamed and removed. */
  readonly open: readonly DeskFile[] = $derived(this.files.filter((file) => this.whyShut(file) === null));
  /** The pages of the files that can be read. */
  readonly pages: readonly PageRef[] = $derived(this.open.flatMap(({ pages }) => pages));
  /** The selected pages, in the order of the desk. */
  readonly chosen: readonly PageRef[] = $derived(this.pages.filter(({ id }) => this.selection.has(id)));
  /** The files the keys act on: those with a selected page, or with none selected, all in `open`. */
  readonly targets: readonly DeskFile[] = $derived(
    this.selected.length === 0
      ? this.open
      : this.open.filter(({ pages }) => pages.some(({ id }) => this.selection.has(id))),
  );
  /** The pages the keys act on: the selected ones, or with none selected, all. */
  readonly targetPages: readonly PageRef[] = $derived(this.selected.length === 0 ? this.pages : this.chosen);

  /** Whether there is nothing on it, nor on its way. */
  readonly empty: boolean = $derived(this.files.length + this.opening.length === 0);

  /** The last thing that happened, for the display. */
  get note(): string {
    return this.#note;
  }

  set note(note: string) {
    this.#note = note;
    this.notes += 1;
  }

  /** What `undo` would take back, as text. */
  get undoes(): string {
    return this.canUndo ? this.#step.note : "";
  }

  /** What `redo` would do, as text. */
  get redoes(): string {
    return this.canRedo ? (this.#undone.at(-1) ?? "") : "";
  }

  get canUndo(): boolean {
    return this.#steps >= 0 && this.#stack.canUndo();
  }

  get canRedo(): boolean {
    // The stack may still have a step that was dropped.
    return this.#steps >= 0 && this.#undone.length > 0;
  }

  get canPaste(): boolean {
    return this.#clip !== null;
  }

  /** Why `file` cannot be read; null if it can. */
  whyShut(file: DeskFile): Shut | null {
    const found = sourcesOf(file).map(({ id }) => this.shut.get(id));
    return found.find((why) => why === "unreadable") ?? found.find((why) => why !== undefined) ?? null;
  }

  /** Why no job can start, as text; null if one can. */
  get busy(): string | null {
    return this.job && `Busy: ${this.job.label}`;
  }

  /** What must be done before `file` can be used, as text; null if nothing. */
  refusal(file: DeskFile): string | null {
    const why = this.whyShut(file);
    return why === null ? null : why === "password" ? NO_PASSWORD : "The file cannot be read any more";
  }

  /** What an action on all files leaves out, as text; empty for nothing. */
  readonly without: string = $derived.by(() => {
    const left = this.files.filter((file) => !this.open.includes(file));
    const why = left.every((file) => this.whyShut(file) === "password") ? "locked" : "not readable";
    return left.length === 0 ? "" : `, without ${LIST.format(left.map(({ name }) => name))} (${why})`;
  });

  constructor() {
    unopened.hear = ({ id }) => {
      this.shut = new Map([...this.shut, [id, "unreadable"]]);
      this.select(this.selected);
    };
  }

  /** The file that has the page. */
  fileWith(page: string): DeskFile | undefined {
    return this.files.find(({ pages }) => pages.some(({ id }) => id === page));
  }

  // Changes

  /**
   * Makes `files` the desk, as one step of undo, and says `note`. Files without pages go, and a new name that another
   * has is numbered; bookmarks added go with their pages. Changes of the same `group` in a row are one step,
   * or none if they come to nothing.
   */
  change(files: readonly DeskFile[], note: string, group?: string): void {
    this.#change(files, () => note, { group });
  }

  /** As `change`; the pages `made` are selected then, and the first has the focus. */
  #change(
    files: readonly DeskFile[],
    say: (files: readonly DeskFile[]) => string,
    { group, made }: { readonly group?: string | undefined; readonly made?: readonly string[] } = {},
  ): void {
    const own = withOwnBookmarks(withOwnPages(files));
    const kept = distinct(
      own.filter(({ pages }) => pages.length > 0),
      this.files,
    );
    const joined = this.#group?.name === group ? this.#group : null;
    if (joined && unchanged(kept, joined.before.files)) {
      this.#drop();
      return;
    }
    const note = say(kept);
    this.#group = group === undefined ? null : { before: joined?.before ?? this.#step, name: group };
    this.#step = { files: kept, note, ...(made && { made }) };
    this.#stack.record(this.#step, group === undefined ? {} : { group });
    this.#undone = [];
    this.#show(kept, note);
    this.#take(made);
  }

  /** Takes the last step back as if it had never been. */
  #drop(): void {
    const step = this.#stack.undo();
    this.#group = null;
    if (step) {
      this.#step = step;
      this.#show(step.files, "");
    }
  }

  /** Selects `pages`, if any are given, and has the first shown and focused. */
  #take(pages: readonly string[] = []): void {
    const [page] = pages;
    if (page !== undefined) {
      this.selected = pages;
      this.made = { focus: true, page };
    }
  }

  /**
   * Puts the files that `made` gives for a file in its place, all as one step: how a tool applies what it did. Throws if
   * one of them has changed since or is gone; a new name does not count. Several for one are a cut,
   * unless it is one of them: then the first of the others is shown.
   */
  swap(made: ReadonlyMap<DeskFile, readonly DeskFile[]>, note: string): void {
    const byId = new Map([...made].map(([file, parts]) => [file.id, { file, parts }]));
    for (const { file } of byId.values()) {
      if (this.files.every(({ id }) => id !== file.id)) {
        throw new Error(`${file.name} was removed meanwhile`);
      }
    }
    const files = this.files.flatMap((now) => {
      const found = byId.get(now.id);
      if (!found) {
        return [now];
      }
      if (!sameContent(found.file, now)) {
        throw new Error(`${now.name} was changed meanwhile`);
      }
      return found.parts.map((part) => (part.name === found.file.name ? { ...part, name: now.name } : part));
    });
    if ([...made].some(([file, parts]) => parts.length > 1 && !parts.includes(file))) {
      this.#happen("cut");
    } else {
      this.job?.made();
    }
    this.change(files, note);
    // One made beside it is to be seen.
    const [page] = [...made].flatMap(([file, parts]) =>
      parts.includes(file) ? parts.filter((part) => part !== file).flatMap(({ pages }) => pages) : [],
    );
    if (page) {
      this.made = { focus: false, page: page.id };
    }
  }

  #happen(kind: Happening): void {
    this.happened = { kind };
  }

  #show(files: readonly DeskFile[], note: string): void {
    this.changing?.(files);
    this.files = files;
    this.#steps += 1;
    const ids = new Set(this.pages.map(({ id }) => id));
    if (this.selected.some((id) => !ids.has(id))) {
      this.selected = this.selected.filter((id) => ids.has(id));
    }
    this.note = note;
    this.#release();
  }

  /** Of the files on it, those that undo and redo bring back, and the pages kept to paste. */
  sources(): Set<Source> {
    const found = new Set(this.#clip ? sourcesOf(this.#clip) : []);
    this.#stack.map((step) => {
      for (const source of step.files.flatMap(sourcesOf)) {
        found.add(source);
      }
      return step;
    });
    return found;
  }

  /** Lets go of the images of sources that no step has any more. */
  #release(): void {
    previews.keep(new Set([...this.sources()].map(({ id }) => id)));
  }

  /** Empties it, with nothing to undo. */
  clear(note: string): void {
    this.#clip = null;
    this.#gap = null;
    this.at = null;
    this.shut = new Map();
    this.#startWith([], note);
  }

  /** Puts `files`, whose passwords are not known, after those here; there is nothing to undo unless there was. */
  restore(files: readonly DeskFile[], rows: ReadonlyMap<string, number>, note: string): void {
    const asking = files.flatMap(sourcesOf).filter((source) => source.kind === "pdf" && source.asks);
    this.shut = new Map([...this.shut, ...asking.map(({ id }) => [id, "password"] as const)]);
    if (this.canUndo || this.canRedo) {
      this.change([...this.files, ...files], note);
    } else {
      this.#startWith(files, note);
    }
    this.rows = new Map([...this.rows, ...rows]);
  }

  #startWith(files: readonly DeskFile[], note: string): void {
    this.#step = { files: withOwnPages(files), note };
    this.#stack.reset(this.#step);
    this.#group = null;
    this.#undone = [];
    this.#show(this.#step.files, note);
  }

  /** Shows `count` rows of the pages of `file`. */
  setRows({ id }: DeskFile, count: number): void {
    this.rows = new Map([...this.rows, [id, count]]);
  }

  /** Makes `file` readable again: asks for the passwords it needs, and tries what did not open. */
  async reopen(file: DeskFile): Promise<void> {
    for (const source of sourcesOf(file)) {
      const why = this.shut.get(source.id);
      if (why !== undefined && source.kind === "pdf" && !(await this.#reopened(source, why, file.name))) {
        return;
      }
    }
    this.#happen("unlock");
    this.note = `${file.name} is open again`;
  }

  /** Whether `source`, for the file `name`, can be read again. */
  async #reopened(source: PdfSource, why: Shut, name: string): Promise<boolean> {
    try {
      if (why === "password") {
        const password = await askPassword({
          check: async (given) => await opensWith(source, given),
          name: source.name,
        });
        if (password === undefined) {
          this.note = `${name} stays locked`;
          return false;
        }
        await recall(source, password);
        await this.#unseal(source);
      } else {
        await (await openSource(source)).close();
      }
    } catch (error) {
      this.refuse(`Cannot open ${source.name}`, plainly(error), `${source.name} not opened`);
      return false;
    }
    this.shut = new Map([...this.shut].filter(([id]) => id !== source.id));
    return true;
  }

  /** Gives the files of `source` back what was typed into them, wherever undo has them: no step of its own. */
  async #unseal(source: PdfSource): Promise<void> {
    const { seal } = source;
    let typed: ReadonlyMap<string, Typed> = new Map();
    if (seal) {
      try {
        const text = await unsealed(source, seal.blob);
        typed = unpackAllTyped(text);
        source.seal = { ...seal, text };
      } catch {
        source.seal = null;
        this.refuse(`Cannot bring back the changes to ${source.name}`, "What was remembered is damaged or gone.");
      }
    }
    const opened = new Map<DeskFile, DeskFile>();
    function open(file: DeskFile): DeskFile {
      if (file.sealed?.source !== source.id) {
        return file;
      }
      const { sealed: _, ...rest } = file;
      const found = opened.get(file) ?? { ...rest, ...typed.get(file.sealed.key) };
      opened.set(file, found);
      return found;
    }
    const steps = new Map<Step, Step>();
    this.#stack.map((step) => {
      const found = { ...step, files: step.files.map(open) };
      steps.set(step, found);
      return found;
    });
    this.#step = steps.get(this.#step) ?? this.#step;
    this.files = this.#step.files;
  }

  undo(): void {
    const { note } = this.#step;
    const step = this.#stack.undo();
    this.#group = null;
    if (step) {
      this.#undone = [...this.#undone, note];
    }
    const before = new Set(this.files.flatMap(({ pages }) => idsOf(pages)));
    this.#go(step, `Undone: ${note}`);
    // Something else, like a compressed copy, was there instead: nothing was brought back.
    const after = new Set(this.files.flatMap(({ pages }) => idsOf(pages)));
    if (before.isSubsetOf(after)) {
      this.#take(idsOf(this.pages).filter((id) => !before.has(id)));
    }
  }

  redo(): void {
    if (!this.canRedo) {
      return;
    }
    const step = this.#stack.redo();
    this.#group = null;
    this.#undone = this.#undone.slice(0, -1);
    this.#go(step, `Redone: ${step?.note}`);
    this.#take(step?.made);
  }

  #go(step: Step | undefined, note: string): void {
    if (step) {
      this.#happen("back");
      this.#step = step;
      this.#show(step.files, note);
    }
  }

  // Selection

  /** Selects the pages `ids`, but for those that cannot be read. */
  select(ids: readonly string[]): void {
    const open = new Set(this.pages.map(({ id }) => id));
    this.selected = this.open.length === this.files.length ? ids : ids.filter((id) => open.has(id));
    this.note = "";
  }

  selectAll(): void {
    this.select(this.pages.map(({ id }) => id));
  }

  /** Selects all pages of `file`, or none of them. */
  selectFile({ pages }: DeskFile, on: boolean): void {
    const ids = new Set(pages.map(({ id }) => id));
    this.select([...this.selected.filter((id) => !ids.has(id)), ...(on ? ids : [])]);
  }

  // Pages

  /** Turns the selected pages clockwise by `quarters`. */
  turn(quarters: number): void {
    this.#edit(
      ({ pages }) => pages.map((page) => (this.selection.has(page.id) ? turned(page, quarters) : page)),
      quarters > 0 ? "rotated right" : "rotated left",
      "turn",
    );
  }

  /** Puts a copy of each selected page after it. */
  duplicate(): void {
    const { chosen, targets } = this;
    if (chosen.length > 0) {
      const copies = new Map(chosen.map((page) => [page.id, copiesOf([page])]));
      this.#happen("land");
      this.#change(
        this.files.map((file) =>
          targets.includes(file)
            ? { ...file, pages: file.pages.flatMap((page) => [page, ...(copies.get(page.id) ?? [])]) }
            : file,
        ),
        () => `${counted(chosen.length, "page")} duplicated`,
        { made: idsOf([...copies.values()].flat()) },
      );
    }
  }

  remove(): void {
    this.#edit(({ pages }) => pages.filter(({ id }) => !this.selection.has(id)), "deleted", "delete");
  }

  /** Whether `shift` moves any page. */
  canShift(by: -1 | 1): boolean {
    return this.targets.some(({ pages }) => shifted(pages, this.selection, by).some((page, at) => page !== pages[at]));
  }

  /** Moves the selected pages one place in their files, later if `by` is 1. */
  shift(by: -1 | 1): void {
    this.#edit(({ pages }) => shifted(pages, this.selection, by), by === 1 ? "moved later" : "moved earlier", "land");
  }

  /** Gives each target file the pages that `edit` does, as `kind`. */
  #edit(edit: (file: DeskFile) => PageRef[], done: string, kind: Happening): void {
    const { chosen, targets } = this;
    if (chosen.length > 0) {
      const files = this.files.map((file) => (targets.includes(file) ? { ...file, pages: edit(file) } : file));
      this.#happen(kind);
      this.change(files, `${counted(chosen.length, "page")} ${done}`);
    }
  }

  /** The selected pages as a file, with the bookmarks added to them; null for none. */
  #part(): DeskFile | null {
    const { chosen, targets } = this;
    const [first] = targets;
    return first && chosen.length > 0
      ? partOf({ ...first, bookmarks: targets.flatMap(({ bookmarks }) => bookmarks) }, chosen)
      : null;
  }

  /** Copies the selected pages to a new file, after the last they are of. */
  extract(): void {
    const { chosen, targets } = this;
    const part = this.#part();
    const last = targets.at(-1);
    if (part && last) {
      const made = copyOf(part);
      this.#happen("land");
      this.#change(
        this.files.toSpliced(this.files.indexOf(last) + 1, 0, made),
        () => `${counted(chosen.length, "page")} copied to a new file`,
        { made: idsOf(made.pages) },
      );
    }
  }

  /**
   * Moves the pages `ids`, the selected ones if not given, to `place`, or to a new file at the end; `kind` happens if
   * that changes anything.
   */
  moveTo(place: Place | null, ids: readonly string[] = this.selected, kind: Happening = "land"): void {
    const moving = new Set(ids);
    const moved = this.pages.filter(({ id }) => moving.has(id));
    const [first] = moved;
    const from = first && this.fileWith(first.id);
    if (!from) {
      return;
    }
    const rest = this.files.map((file) =>
      file.pages.some(({ id }) => moving.has(id))
        ? { ...file, pages: file.pages.filter(({ id }) => !moving.has(id)) }
        : file,
    );
    const pages = counted(moved.length, "page");
    const made = idsOf(moved);
    if (place === null) {
      this.#happen(kind);
      this.#change([...rest, partOf(from, moved)], () => `${pages} moved to a new file`, { made });
      return;
    }
    const into = this.open.find(({ id }) => id === place.file);
    if (!into) {
      return;
    }
    // A page that moves too is no place: the next that stays is.
    const after = into.pages.slice(into.pages.findIndex(({ id }) => id === place.before));
    const before = place.before === null ? null : (after.find(({ id }) => !moving.has(id))?.id ?? null);
    const files = insert(rest, { bookmarks: [], pages: moved }, { before, file: place.file });
    if (files.some(({ pages: now }, file) => now.some((page, index) => page !== this.files[file]?.pages[index]))) {
      this.#happen(kind);
      this.#change(files, () => (from === into ? `${pages} moved` : `${pages} moved to ${into.name}`), { made });
    }
  }

  /** Puts the images of `file` on `paper`. */
  setPaper(file: DeskFile, paper: Paper): void {
    const pages = file.pages.map((page) => (page.source.kind === "image" ? { ...page, paper } : page));
    this.change(
      this.files.map((other) => (other === file ? { ...file, pages } : other)),
      `Page size of ${file.name} changed`,
    );
  }

  /** Keeps the selected pages for `paste`. */
  copy(): void {
    const part = this.#part();
    if (part) {
      this.#clip = part;
      this.#happen("copy");
      const pages = counted(this.chosen.length, "page");
      this.note = `${pages} copied`;
      // So that what else is there is newer (console/clipboard.ts). Refused, it is no loss.
      navigator.clipboard?.writeText(`${pages} of ${part.name}`).catch(() => undefined);
    }
  }

  /** As `copy`, and takes them off the desk. */
  cut(): void {
    const { at, chosen, files, selection, targets } = this;
    const [first] = chosen;
    const file = first && this.fileWith(first.id);
    if (!file) {
      return;
    }
    const before = file.pages.slice(file.pages.indexOf(first)).find(({ id }) => !selection.has(id))?.id ?? null;
    const focused = at === null ? undefined : this.fileWith(at);
    const place = focused?.pages.findIndex(({ id }) => id === at) ?? 0;
    this.copy();
    this.happened = { kind: "delete" };
    // Bookmarks to them are kept with them.
    const rest = files.map((other) =>
      targets.includes(other)
        ? {
            ...other,
            bookmarks: other.bookmarks.filter(({ page }) => !selection.has(page)),
            pages: other.pages.filter(({ id }) => !selection.has(id)),
          }
        : other,
    );
    this.change(rest, `${counted(chosen.length, "page")} cut`);
    const left = this.files.find(({ id }) => id === focused?.id)?.pages ?? [];
    const near = left.find(({ id }) => id === at) ?? left[place] ?? left.at(-1) ?? this.pages[0];
    this.#gap = { before, file, files: this.files, index: files.indexOf(file), near: near?.id };
  }

  /** Puts `made`, of the pages cut from there, back. */
  #refill({ before, file, index }: Gap, made: DeskFile): void {
    const { bookmarks, pages } = made;
    const files = this.files.some(({ id }) => id === file.id)
      ? insert(this.files, made, { before, file: file.id })
      : this.files.toSpliced(index, 0, partOf({ ...file, bookmarks }, pages));
    this.#change(files, () => `${counted(pages.length, "page")} pasted into ${file.name}`, { made: idsOf(pages) });
  }

  /**
   * Puts copies of the pages kept after the last selected page, else, just after they were cut, where they were, else
   * after the page focused last, else in a new file.
   */
  paste(): void {
    const made = this.#clip && copyOf(this.#clip);
    const [first] = made?.pages ?? [];
    if (!(made && first)) {
      return;
    }
    const { bookmarks, pages } = made;
    this.#happen("land");
    const gap = this.#gap;
    const unmoved = this.at === null || this.at === gap?.near || !this.fileWith(this.at);
    if (gap?.files === this.files && this.selected.length === 0 && unmoved) {
      this.#refill(gap, made);
      return;
    }
    const after = this.chosen.at(-1)?.id ?? this.at;
    const into = after === null ? undefined : this.open.find(({ pages: its }) => its.some(({ id }) => id === after));
    const next = into?.pages[into.pages.findIndex(({ id }) => id === after) + 1];
    const files = into
      ? insert(this.files, made, { before: next?.id ?? null, file: into.id })
      : [...this.files, { ...fileOf(first.source), bookmarks, pages }];
    this.#change(files, () => `${counted(pages.length, "page")} pasted into ${into?.name ?? "a new file"}`, {
      made: idsOf(pages),
    });
  }

  /** Puts a blank page, as large as the last one shows, at the end of `file`. */
  addBlank(file: DeskFile): void {
    const last = file.pages.at(-1);
    if (last) {
      const place = { before: null, file: file.id };
      const pages = pagesOf(blank(sizeOf(last)));
      this.#happen("land");
      this.#change(insert(this.files, { bookmarks: [], pages }, place), () => `Blank page added to ${file.name}`, {
        made: idsOf(pages),
      });
    }
  }

  // Files

  /** Cuts the file in two before the page. */
  cutBefore(page: string): void {
    const file = this.fileWith(page);
    const index = file?.pages.findIndex(({ id }) => id === page) ?? 0;
    if (file && index > 0) {
      this.happened = { kind: "cut" };
      const parts = [{ ...file, pages: file.pages.slice(0, index) }, partOf(file, file.pages.slice(index))];
      this.change(
        this.files.flatMap((other) => (other === file ? parts : [other])),
        `${file.name} cut in two`,
      );
    }
  }

  /** Renames `file`; without a name it keeps its own. */
  rename(file: DeskFile, given: string): void {
    const name = given.trim();
    if (name === "") {
      this.note = `A file needs a name: ${file.name} keeps its own`;
    } else if (pdfName(name) !== file.name) {
      this.#change(
        this.files.map((other) => (other.id === file.id ? { ...other, name: pdfName(name) } : other)),
        (files) => `Renamed to ${nameIn(files, file.id)}`,
      );
    }
  }

  duplicateFile(file: DeskFile): void {
    this.#happen("land");
    const copy = copyOf(file);
    this.#change(
      this.files.flatMap((other) => (other === file ? [file, copy] : [other])),
      () => `${file.name} duplicated`,
      { made: idsOf(copy.pages) },
    );
  }

  removeFile(file: DeskFile): void {
    this.happened = { kind: "delete" };
    this.change(
      this.files.filter((other) => other !== file),
      `${file.name} removed`,
    );
  }

  /** Moves the file `id` before the file `before`, or to the end; `kind` happens if that changes anything. */
  moveFile(id: string, before: string | null, kind: Happening = "land"): void {
    const file = this.files.find((other) => other.id === id);
    if (file && id !== before) {
      const rest = this.files.filter((other) => other !== file);
      const index = rest.findIndex((other) => other.id === before);
      const files = rest.toSpliced(index === -1 ? rest.length : index, 0, file);
      if (files.some((other, at) => other !== this.files[at])) {
        this.#happen(kind);
        this.change(files, `${file.name} moved`);
      }
    }
  }

  /** Puts all pages of the file `id` at the end of the file `into`. */
  append(id: string, into: string): void {
    const file = this.files.find((other) => other.id === id);
    if (file && id !== into) {
      this.moveTo(
        { before: null, file: into },
        file.pages.map((page) => page.id),
        "staple",
      );
    }
  }

  /** Joins the targets, whole, into one where the first is, whose name the user may type then. */
  merge(): void {
    const { targets } = this;
    const [first, ...others] = targets;
    if (first && others.length > 0) {
      const pages = targets.flatMap((file) => file.pages);
      this.happened = { kind: "staple" };
      // Emptied, the others go, once their bookmarks followed their pages.
      const without = targets === this.open ? this.without : "";
      this.#change(
        this.files.map((file) => {
          if (file === first) {
            return { ...file, name: MERGED, pages };
          }
          return targets.includes(file) ? { ...file, pages: [] } : file;
        }),
        (files) => `Merged ${counted(targets.length, "file")} into ${nameIn(files, first.id)}${without}`,
      );
      this.naming = first.id;
    }
  }

  /** Whether some target takes a password. */
  readonly canUnlock: boolean = $derived(this.targets.some(locked));

  /** Takes the password off the targets. */
  unlock(): void {
    const found = this.targets.filter(locked);
    if (found.length > 0) {
      this.#happen("unlock");
      this.change(
        this.files.map((file) => (found.includes(file) ? { ...file, unlocked: true } : file)),
        `Unlocked ${found.length === 1 ? found[0]?.name : counted(found.length, "file")}`,
      );
    }
  }

  // Opening

  /** Runs `task` before any file added from now on is opened. */
  first(task: () => Promise<void>): void {
    this.#queue = this.#queue.then(task);
  }

  /**
   * Opens `files` one after another: each PDF is a file on the desk, the images together one more; with `place` all are
   * pages there instead. All is one step, also with others of the same `group`.
   */
  add(files: Iterable<File>, place?: Place, group: string = crypto.randomUUID()): void {
    const images: File[] = [];
    for (const file of files) {
      if (!isImage(file)) {
        this.#open([file], group, place);
      } else if (images.push(file) === 1) {
        this.#open(images, group, place);
      }
    }
  }

  /** Gives up on the files still to open. */
  cancelOpening(): void {
    const count = this.opening.reduce((sum, { files }) => sum + files.length, 0);
    this.#batch = {};
    this.opening = [];
    this.note = `Cancelled: ${counted(count, "file")} not added`;
    this.#tellRefused();
  }

  /** Waits until no file opens and no job runs. */
  async rest(): Promise<void> {
    while (this.job !== null || this.opening.length > 0) {
      await Promise.all([this.#queue, this.#running]);
    }
  }

  /** Opens `files`, a PDF or images, once those before are. */
  #open(files: readonly File[], group: string, place: Place | undefined): void {
    const [first] = files;
    if (!first) {
      return;
    }
    const batch = this.#batch;
    const waiting = { files, name: first.name };
    this.opening = [...this.opening, waiting];
    this.#queue = this.#queue.then(async () => {
      if (this.#batch !== batch) {
        return;
      }
      this.note = `Opening ${first.name}`;
      const sources: Source[] = [];
      for (const file of files) {
        const source = await this.#read(file);
        if (this.#batch !== batch) {
          return;
        }
        if (source) {
          sources.push(source);
        }
      }
      this.opening = this.opening.filter((other) => other !== waiting);
      this.#place(sources, group, place);
      this.#tellRefused();
    });
  }

  /** Has the files `names`, which are not opened because of `why`, told of with others of their batch. */
  turnAway(names: readonly string[], why: string): void {
    this.#refused = [...this.#refused, ...names.map((name) => ({ name, why }))];
    this.first(async () => this.#tellRefused());
  }

  /** Tells of the files that did not open, all at once, when no more are to open. */
  #tellRefused(): void {
    const refused = this.#refused;
    const [first] = refused;
    if (!first || this.opening.length > 0) {
      return;
    }
    this.#refused = [];
    if (refused.length === 1) {
      this.refuse(`Cannot open ${first.name}`, first.why, `${first.name} not opened`);
      return;
    }
    const told = `${refused.length} files`;
    const named = refused.slice(0, NAMED).map(({ name, why }) => `${name}: ${why}`);
    const more = refused.length > NAMED ? [`And ${refused.length - NAMED} more.`] : [];
    this.refuse(`${told} could not be opened`, [...named, ...more].join(" "), `${told} not opened`);
  }

  async #read(file: File): Promise<Source | null> {
    try {
      return await (isImage(file) ? readImage(file.name, file) : readPdf(file.name, file));
    } catch (error) {
      if (error instanceof Cancelled) {
        this.note = `${file.name} not opened`;
      } else {
        this.#refused = [...this.#refused, { name: file.name, why: plainly(error) }];
      }
      return null;
    }
  }

  #place(sources: readonly Source[], group: string, place: Place | undefined): void {
    const [first] = sources;
    if (!first) {
      return;
    }
    // Once for those added together.
    if (this.opening.length === 0) {
      this.#happen("land");
    }
    const pages = sources.flatMap(pagesOf);
    const into = this.open.find(({ id }) => id === place?.file);
    if (this.#added.group !== group || this.#added.step !== this.#step) {
      this.#added = { ...NONE_ADDED, group };
    }
    const { files, into: joined } = this.#added;
    if (files.length + joined.size === 0 && pages[0]) {
      this.made = { focus: false, page: pages[0].id };
    }
    if (into && place) {
      const count = (joined.get(into.id) ?? 0) + pages.length;
      this.#added = { ...this.#added, into: new Map([...joined, [into.id, count]]) };
      this.#change(insert(this.files, { bookmarks: [], pages }, place), (now) => addedTo(now, this.#added), { group });
      this.#added = { ...this.#added, step: this.#step };
      return;
    }
    const file = { ...(sources.length > 1 ? fileOf(first, "images") : fileOf(first)), pages };
    this.#added = {
      ...this.#added,
      files: [...files, file.id],
      ...(sources.length > 1 && { images: { count: sources.length, file: file.id } }),
    };
    this.#change([...this.files, file], (now) => addedTo(now, this.#added), { group });
    this.#added = { ...this.#added, step: this.#step };
  }

  /**
   * How every failure and refusal is told: heard, on the display as `note`, and by a toast that stays until dismissed.
   * `why` is for the person (`plainly`); what was told before of the same `about` goes.
   */
  refuse(title: string, why: string, note: string = title, about: string = title): void {
    this.#happen("error");
    this.note = note;
    toast.error(title, {
      cancel: { label: "Dismiss" },
      description: why,
      duration: Number.POSITIVE_INFINITY,
      id: about,
    });
  }

  // Jobs

  /**
   * Runs `task`, one at a time; shows its progress and its error. `label` says what it does, like `Splitting`, `about`
   * to what, if not to what the keys act on. It is `done` only if something came of it (`Job.came`).
   */
  async run(label: string, task: (job: Job) => Promise<void>, about?: string): Promise<void> {
    if (this.job !== null) {
      return;
    }
    const job = new Job(label, about);
    const over = Promise.withResolvers<void>();
    this.#running = over.promise;
    this.job = job;
    this.note = "";
    try {
      await task(job);
      if (job.came) {
        this.#happen("done");
      }
    } catch (error) {
      if (error instanceof Cancelled || (await failedWith(error, "Cancelled"))) {
        this.note = "Cancelled";
      } else {
        this.refuse(`${label} failed`, plainly(error));
      }
    } finally {
      this.job = null;
      over.resolve();
    }
  }

  /** Downloads `files`, all that can be read if not given: one as itself, several as a ZIP. One that fails is named, and left out. */
  async download(files: readonly DeskFile[] = this.open): Promise<void> {
    const without = files === this.open ? this.without : "";
    const about = files.length === 1 ? files[0]?.name : counted(files.length, "file");
    await this.run(
      "Saving",
      async (job) => {
        const entries: { blob: Blob; name: string }[] = [];
        const failed: { name: string; why: string }[] = [];
        for (const [done, file] of files.entries()) {
          job.step(done, files.length);
          try {
            entries.push({ blob: await build(file, job), name: file.name });
          } catch (error) {
            if (error instanceof Cancelled || (await failedWith(error, "Cancelled"))) {
              throw error;
            }
            failed.push({ name: file.name, why: plainly(error) });
          }
        }
        const names = LIST.format(failed.map(({ name }) => name));
        await this.save(entries, job, undefined, names === "" ? without : `${without}, without ${names}`);
        if (names !== "") {
          const [first, ...others] = failed;
          const why = others.length === 0 ? first?.why : failed.map((each) => `${each.name}: ${each.why}`).join(" ");
          this.refuse(`Cannot download ${names}`, why ?? "", entries.length > 0 ? this.note : undefined);
        }
      },
      about,
    );
  }

  /** Downloads `entries`, one as itself, several as the ZIP `archive`; says what is left out, `without`. */
  async save(
    entries: readonly { readonly blob: Blob; readonly name: string }[],
    job: Job,
    archive = "starlightpdf.zip",
    without = "",
  ): Promise<void> {
    const [first] = entries;
    if (first) {
      const { blob, name } = entries.length === 1 ? first : { blob: await zip(entries, job), name: archive };
      job.step(1, 1);
      saveAs(name, blob);
      job.made();
      // First, as the end of a long line may not show.
      const left = without === "" ? "" : `${without.slice(1)}:`;
      this.note = `Saved${left} ${name}, ${formatFileSize(blob.size)}`;
    }
  }
}

// One for the page: the site is prerendered, so no server shares it between requests.
export const desk = new Desk();
