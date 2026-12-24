// A file on the desk, as plain immutable values. Every change makes a new one, so a snapshot is an array of them.
import type { InfoDictionary } from "starlightpdf";
import { baseName, type Size } from "../library.ts";
import { type Paper, placeImage } from "./place.ts";
import type { PdfSource, Source } from "./source.ts";

/** In degrees. */
export const QUARTER = 90;
const FULL_TURN = 4;
const EXTENSION = /\.pdf$/iu;
/** What a name cannot have: controls, and what is part of a path or Windows refuses. */
const REFUSED = /[\p{Cc}"*/:<>?\\|]+/gu;
/** Dots at the start hide a file, or lead out of a folder. */
const HIDDEN = /^[._]*\.[._]*/u;
/** Windows drops them. */
const LOOSE_END = /[. ]+$/u;

export interface PageRef {
  /** Unique on the desk. */
  readonly id: string;
  /** In `source`, from 0. */
  readonly index: number;
  /** What an image lies on. */
  readonly paper: Paper;
  readonly source: Source;
  /** The clockwise quarter turns added, 0 to 3. */
  readonly turns: number;
}

export type InfoEdits = { readonly [Key in keyof InfoDictionary]?: string };

export interface AddedBookmark {
  readonly id: string;
  /** The `id` of the page it leads to, wherever that is moved in the file; gone with it. */
  readonly page: string;
  /** The `id` of the bookmark it is under, added or in the PDF (outline.ts); at the top if that is gone or none. */
  readonly parent?: string;
  readonly title: string;
}

/** Where what was typed into a file is, while the password that protects it is not known (seal.ts). */
export interface Sealed {
  /** Which of those there. */
  readonly key: string;
  /** The `id` of the PDF. */
  readonly source: string;
}

export interface DeskFile {
  /** Its size in bytes before the last change that remade it, to show against its size now. */
  readonly before: number | null;
  /** Added at the end of those it has. */
  readonly bookmarks: readonly AddedBookmark[];
  readonly id: string;
  /** The entries of its information dictionary that change. */
  readonly info: InfoEdits;
  /** Its download name, ending in `.pdf`. */
  readonly name: string;
  /** Whose information dictionary it has; null for none. */
  readonly origin: PdfSource | null;
  readonly pages: readonly PageRef[];
  /** Until then it has no `info` and no `bookmarks`. */
  readonly sealed?: Sealed;
  /** Whether its password goes. */
  readonly unlocked: boolean;
}

export function newId(): string {
  return crypto.randomUUID();
}

export function pagesOf(source: Source): PageRef[] {
  return source.sizes.map((_, index) => ({ id: newId(), index, paper: "fit", source, turns: 0 }));
}

/** `name` as a download name: one that every system takes, and no path. */
export function pdfName(name: string): string {
  const base = name.replace(EXTENSION, "").replace(REFUSED, "_").replace(HIDDEN, "_").replace(LOOSE_END, "_");
  return `${base}.pdf`;
}

/** A file of all of `source`. */
export function fileOf(source: Source, name = source.kind === "image" ? baseName(source.name) : source.name): DeskFile {
  return {
    before: null,
    bookmarks: [],
    id: newId(),
    info: {},
    name: pdfName(name),
    origin: source.kind === "pdf" ? source : null,
    pages: pagesOf(source),
    unlocked: false,
  };
}

/** A new file of `pages` of `file`, with its information and its bookmarks to them. */
export function partOf(file: DeskFile, pages: readonly PageRef[], name = file.name): DeskFile {
  const bookmarks = file.bookmarks.filter(({ page }) => pages.some(({ id }) => id === page));
  return { ...file, before: null, bookmarks, id: newId(), name: pdfName(name), pages };
}

/** `files` where a page that is there twice has another id the second time. */
export function withOwnPages(files: readonly DeskFile[]): DeskFile[] {
  const seen = new Set<string>();
  function own(page: PageRef): PageRef {
    const kept = seen.has(page.id) ? { ...page, id: newId() } : page;
    seen.add(kept.id);
    return kept;
  }
  return files.map((file) => {
    const pages = file.pages.map(own);
    return pages.some((page, index) => page !== file.pages[index]) ? { ...file, pages } : file;
  });
}

/** `pages` with ids of their own. */
export function copiesOf(pages: readonly PageRef[]): PageRef[] {
  return pages.map((page) => ({ ...page, id: newId() }));
}

/** A copy of `file` whose pages are its own. */
export function copyOf(file: DeskFile): DeskFile {
  const pages = copiesOf(file.pages);
  const ids = new Map(file.bookmarks.map(({ id }) => [id, newId()]));
  const bookmarks = file.bookmarks.map((bookmark) => ({
    ...bookmark,
    id: ids.get(bookmark.id) ?? newId(),
    page: pages[file.pages.findIndex(({ id }) => id === bookmark.page)]?.id ?? "",
    ...(bookmark.parent !== undefined && { parent: ids.get(bookmark.parent) ?? bookmark.parent }),
  }));
  return { ...file, bookmarks, id: newId(), pages };
}

/** `files` with each bookmark added in the file that has its page now, after those there; if none has, where it was. */
export function withOwnBookmarks(files: readonly DeskFile[]): DeskFile[] {
  const homes = new Map(files.flatMap(({ id, pages }) => pages.map((page) => [page.id, id])));
  const all = new Set(files.flatMap(({ bookmarks }) => bookmarks));
  return files.map((file) => {
    const own = file.bookmarks.filter(({ page }) => (homes.get(page) ?? file.id) === file.id);
    const others = [...all].filter((bookmark) => homes.get(bookmark.page) === file.id && !own.includes(bookmark));
    return others.length === 0 && own.length === file.bookmarks.length
      ? file
      : { ...file, bookmarks: [...own, ...others] };
  });
}

export function turned(page: PageRef, quarters: number): PageRef {
  return { ...page, turns: (page.turns + quarters + FULL_TURN) % FULL_TURN };
}

/** The size of `page` as shown, in points. */
export function sizeOf({ index, paper, source, turns }: PageRef): Size {
  const size = source.sizes[index] ?? { height: 1, width: 1 };
  const { height, width } = source.kind === "image" ? placeImage(size, paper).page : size;
  return turns % 2 === 0 ? { height, width } : { height: width, width: height };
}

/**
 * The one PDF whose pages `file` has, all of them in their order, if so: then the file is that PDF, changed, and keeps
 * its bookmarks, form fields, password and the like. Else it is rebuilt of its pages, without them; so is a file with
 * the pages of another alone, as it keeps its own information.
 */
export function pristine({ origin, pages }: DeskFile): PdfSource | null {
  const source = pages[0]?.source;
  return source?.kind === "pdf" &&
    source === (origin ?? source) &&
    pages.length === source.sizes.length &&
    pages.every((page, index) => page.source === source && page.index === index)
    ? source
    : null;
}

/** Whether `file` is its source as it was opened. */
export function untouched(file: DeskFile): boolean {
  return (
    pristine(file) !== null &&
    !(file.unlocked || file.sealed) &&
    file.bookmarks.length === 0 &&
    Object.keys(file.info).length === 0 &&
    file.pages.every(({ turns }) => turns === 0)
  );
}

/** The PDFs `file` has pages of. */
export function pdfsOf({ pages }: DeskFile): PdfSource[] {
  return [...new Set(pages.map(({ source }) => source))].filter((source) => source.kind === "pdf");
}

/** What `file` is made of. */
export function sourcesOf({ origin, pages }: DeskFile): Source[] {
  const found = new Set(pages.map(({ source }) => source));
  return [...(origin ? found.add(origin) : found)];
}

/** What `page` of `file` is, at `index`: where it is from, unless its place says so. */
export function labelOf({ origin }: DeskFile, { index: from, source, turns }: PageRef, index: number): string {
  const label = [`Page ${index + 1}`];
  if (source.kind === "blank") {
    label.push("blank");
  } else if (source.kind === "image") {
    label.push(source.name);
  } else if (source !== origin || from !== index) {
    label.push(`page ${from + 1} of ${source.name}`);
  }
  if (turns > 0) {
    label.push(`turned ${turns * QUARTER}°`);
  }
  return label.join(", ");
}

/** Whether a download of `file` takes a password. */
export function locked(file: DeskFile): boolean {
  return !file.unlocked && pristine(file)?.encrypted === true;
}

/** What a download of `file` leaves out of the PDFs it is made of, by name; bookmarks are counted (outline.ts). */
export function lossesOf(file: DeskFile): readonly string[] {
  if (pristine(file)) {
    return [];
  }
  // What protected the PDF another page is from is no loss to this file.
  const { origin, unlocked } = file;
  const protection = origin?.encrypted && !unlocked ? [origin.asks ? "password" : "restrictions"] : [];
  return [...new Set([...protection, ...pdfsOf(file).flatMap(({ loses }) => loses)])];
}

/** Its size in bytes, known only while nothing changed since it was opened or saved. */
export function bytesOf(file: DeskFile): number | null {
  return untouched(file) ? (pristine(file)?.blob.size ?? null) : null;
}
