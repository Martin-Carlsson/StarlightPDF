// The bookmarks a PDF came with, and those that a file made of its pages keeps.
import type { BookmarkInfo, Document, Bookmark as Found } from "starlightpdf";
import { type AddedBookmark, type DeskFile, lossesOf, pdfsOf, pristine } from "./file.ts";

/** A bookmark and those nested in it. */
export interface Bookmark extends BookmarkInfo {
  readonly children: readonly Bookmark[];
  /** Unique, the same in every file that has it. An added bookmark names its parent by it. */
  readonly id: string;
}

/** A target on a page: its number, and how it shows there (RFC 8118, 3). */
const ON_PAGE = /^#page=(?<number>\d+)(?<view>.*)$/u;
/** A target by a name, whose page the library does not tell. */
export const NAMED = "#nameddest=";

async function read(found: AsyncIterable<Found>, prefix: string): Promise<Bookmark[]> {
  const bookmarks: Bookmark[] = [];
  for await (const bookmark of found) {
    const id = `${prefix}${bookmarks.length}`;
    bookmarks.push({ ...(await bookmark.info()), children: await nested(bookmark, `${id}.`), id });
  }
  return bookmarks;
}

async function nested(bookmark: Found, prefix: string): Promise<Bookmark[]> {
  return await read(bookmark.children(), prefix);
}

/** The bookmarks of `pdf`, whose ids start with `source`. */
export async function readOutline(pdf: Document, source: string): Promise<Bookmark[]> {
  return await read(pdf.bookmarks(), `${source}/`);
}

function countOf(bookmarks: readonly Bookmark[]): number {
  return bookmarks.reduce((sum, { children }) => sum + 1 + countOf(children), 0);
}

/** `bookmark` as `file` has it: none if its page is not there, but those in it that are. */
function kept(
  bookmark: Bookmark,
  file: { readonly own: boolean; readonly pages: ReadonlyMap<number, number> },
): Bookmark[] {
  const children = bookmark.children.flatMap((child) => kept(child, file));
  const { number, view } = ON_PAGE.exec(bookmark.target)?.groups ?? {};
  if (number !== undefined) {
    const page = file.pages.get(Number(number));
    return page === undefined ? children : [{ ...bookmark, children, target: `#page=${page}${view}` }];
  }
  // The library does not tell which page a name leads to, and a file made anew has no names.
  if (bookmark.target.startsWith(NAMED)) {
    return children;
  }
  // It leads to no page: a heading goes with what is in it, a link with its file.
  return (bookmark.children.length === 0 ? file.own : children.length > 0) ? [{ ...bookmark, children }] : [];
}

/**
 * The bookmarks that a download of `file` has of the PDFs it is made of, in the order of its pages; those added in it
 * come after.
 */
export function outlineOf(file: DeskFile): readonly Bookmark[] {
  return (
    pristine(file)?.outline ??
    pdfsOf(file).flatMap((source) => {
      const pages = new Map<number, number>();
      for (const [index, page] of file.pages.entries()) {
        if (page.source === source && !pages.has(page.index + 1)) {
          pages.set(page.index + 1, index + 1);
        }
      }
      const own = source === file.origin || pages.size === source.sizes.length;
      return source.outline.flatMap((bookmark) => kept(bookmark, { own, pages }));
    })
  );
}

/** How many bookmarks a download of `file` leaves out of the PDFs it is made of, of how many. */
export function lostBookmarks(file: DeskFile): { lost: number; of: number } {
  const of = pdfsOf(file).reduce((sum, { outline }) => sum + countOf(outline), 0);
  return { lost: of - countOf(outlineOf(file)), of };
}

/** What `file` loses once it is remade, as its pages are no longer those of one PDF. */
export function lostOf(file: DeskFile): string[] {
  return [...lossesOf(file), ...(lostBookmarks(file).lost > 0 ? ["some bookmarks"] : [])];
}

/** The added bookmarks whose page `file` still has: a download leaves the others out. */
export function addedIn({ bookmarks, pages }: DeskFile): AddedBookmark[] {
  return bookmarks.filter(({ page }) => pages.some(({ id }) => id === page));
}

function idsIn(bookmarks: readonly Bookmark[]): string[] {
  return bookmarks.flatMap(({ children, id }) => [id, ...idsIn(children)]);
}

/** `addedIn` by the id of the bookmark each is under; by null those at the top, as are those whose parent is gone. */
export function addedUnder(file: DeskFile): ReadonlyMap<string | null, readonly AddedBookmark[]> {
  const added = addedIn(file);
  const ids = new Set([...idsIn(outlineOf(file)), ...added.map(({ id }) => id)]);
  return Map.groupBy(added, ({ parent }) => (parent !== undefined && ids.has(parent) ? parent : null));
}

/** Adds `bookmarks` to `pdf`, under `parent` if given; gives each by its id. */
export async function writeOutline(
  pdf: Document,
  bookmarks: readonly Bookmark[],
  parent: Found | null = null,
): Promise<Map<string, Found>> {
  const written = new Map<string, Found>();
  for (const { children, id, ...options } of bookmarks) {
    const bookmark = await pdf.addBookmark(parent, options);
    written.set(id, bookmark);
    for (const [key, child] of await writeOutline(pdf, children, bookmark)) {
      written.set(key, child);
    }
  }
  return written;
}

/** The bookmark of `pdf` that `readOutline`, given `source`, gave `id`; undefined if there is none. */
export async function bookmarkAt(pdf: Document, source: string, id: string): Promise<Found | undefined> {
  const start = `${source}/`;
  if (!id.startsWith(start)) {
    return;
  }
  let found: Found | undefined;
  let among = pdf.bookmarks();
  for (const step of id.slice(start.length).split(".")) {
    found = (await Array.fromAsync(among))[Number(step)];
    if (!found) {
      return;
    }
    among = found.children();
  }
  return found;
}
