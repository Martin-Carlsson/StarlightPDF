import type { TreeItemData } from "@ui-sdk/svelte/tree";
import type { InfoDictionary } from "starlightpdf";
import { type DeskFile, pristine } from "../../desk/file.ts";
import { addedUnder, type Bookmark, outlineOf } from "../../desk/outline.ts";
import { openSource, type PdfSource } from "../../desk/source.ts";

const LINE_BREAKS = /[\r\n]/gu;
const NAMED = /^#nameddest=/u;
const PAGE = /^#page=(?<page>\d+)/u;
/** A date as the library has it (ISO 8601): a time, and maybe its zone. */
const DATE = /^(?<time>\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2})(?<zone>.*)$/u;
const MINUTES = 60;

interface Labelled {
  readonly key: keyof InfoDictionary;
  readonly label: string;
}

export const FIELDS = [
  { key: "title", label: "Title" },
  { key: "author", label: "Author" },
  { key: "subject", label: "Subject" },
  { key: "keywords", label: "Keywords" },
  { key: "creator", label: "Creator" },
  { key: "producer", label: "Producer" },
] as const satisfies readonly Labelled[];

export const DATES = [
  { key: "created", label: "Created" },
  { key: "modified", label: "Modified" },
] as const satisfies readonly Labelled[];

export type Details = Readonly<InfoDictionary>;

/** A file and what it has before the desk's changes. */
export interface Item {
  readonly details: Details;
  readonly file: DeskFile;
}

/** A bookmark of the file or one added; its `value` is its id. */
export interface Entry extends TreeItemData {
  readonly added: boolean;
  readonly children?: Entry[];
  readonly label: string;
  /** Its page or address; empty for none. */
  readonly target: string;
}

const NONE: Details = {
  author: "",
  created: "",
  creator: "",
  keywords: "",
  modified: "",
  producer: "",
  subject: "",
  title: "",
};
const known = new WeakMap<PdfSource, Promise<Details>>();

/** `text` as a one-line input holds it, so that showing it is no change. */
function oneLine(text: string): string {
  return text.replace(LINE_BREAKS, "");
}

/** The PDF whose information dictionary a download of `file` starts from. */
export function basisOf(file: DeskFile): PdfSource | null {
  return pristine(file) ?? file.origin;
}

async function readDetails(source: PdfSource): Promise<Details> {
  const pdf = await openSource(source);
  try {
    return await pdf.infoDictionary();
  } finally {
    await pdf.close();
  }
}

/** What `source` has, read once; again if that failed. */
export async function detailsOf(source: PdfSource | null): Promise<Details> {
  if (source === null) {
    return NONE;
  }
  const found = known.get(source) ?? readDetails(source);
  known.set(source, found);
  try {
    return await found;
  } catch (error) {
    known.delete(source);
    throw error;
  }
}

/** What the field `key` shows. */
export function shownIn({ details, file: { info } }: Item, key: keyof InfoDictionary): string {
  return info[key] ?? oneLine(details[key]);
}

/** Whether `one` and `other` are the same text, or dates of the same moment, whatever their zones. */
function same(one: string, other: string): boolean {
  return one === other || (hasZone(one) && hasZone(other) && Date.parse(one) === Date.parse(other));
}

/** What the field `key` of all `items` shows; null if they differ. */
export function commonIn(items: readonly Item[], key: keyof InfoDictionary): string | null {
  const [first = "", ...others] = items.map((item) => shownIn(item, key));
  return others.every((other) => same(first, other)) ? first : null;
}

/** The file with `value` in the field `key`; what it had before is no change, so it keeps its bytes. */
export function withValue({ details, file }: Item, key: keyof InfoDictionary, value: string): DeskFile {
  const { [key]: _, ...others } = file.info;
  return { ...file, info: same(value, oneLine(details[key])) ? others : { ...others, [key]: value } };
}

/** The file with what `info` has in the field `key`. */
export function withFormer(file: DeskFile, key: keyof InfoDictionary, info: DeskFile["info"]): DeskFile {
  const { [key]: _, ...others } = file.info;
  const former = info[key];
  return { ...file, info: former === undefined ? others : { ...others, [key]: former } };
}

/** The time zone of this device at `time`, like `+02:00`. */
function zoneAt(time: string): string {
  const ahead = -new Date(time).getTimezoneOffset();
  const [hours, minutes] = [Math.floor(Math.abs(ahead) / MINUTES), Math.abs(ahead) % MINUTES].map((part) =>
    String(part).padStart(2, "0"),
  );
  return `${ahead < 0 ? "-" : "+"}${hours}:${minutes}`;
}

/** The time that a date field shows for `date`, without its zone; null for none. */
export function timeOf(date: string): string | null {
  return DATE.exec(date)?.groups?.["time"] ?? null;
}

/** The zone of `date`, for the user; null for none. */
export function zoneOf(date: string): string | null {
  const zone = DATE.exec(date)?.groups?.["zone"] ?? "";
  return zone === "" ? null : zone.replace("Z", "+00:00");
}

function hasZone(date: string): boolean {
  return zoneOf(date) !== null;
}

/** `time`, given for the date field `key` of all `items`, with the zone it shows, or theirs, or that of this device. */
export function dateOf(items: readonly Item[], key: (typeof DATES)[number]["key"], time: string): string {
  const common = commonIn(items, key);
  const dates = common ? [common] : items.map(({ details }) => details[key]);
  const [zone, ...others] = new Set(dates.flatMap((date) => DATE.exec(date)?.groups?.["zone"] ?? []));
  return `${time}${zone === undefined || others.length > 0 ? zoneAt(time) : zone}`;
}

/** How `target` reads: its page, the name of a destination, or its address. */
function targetName(target: string): string {
  const { page } = PAGE.exec(target)?.groups ?? {};
  return page === undefined ? target.replace(NAMED, "") : `Page ${page}`;
}

/** The bookmarks a download of `file` has; each added one after those of its parent. */
export function entriesOf(file: DeskFile): Entry[] {
  const under = addedUnder(file);
  function added(parent: string | null): Entry[] {
    return (under.get(parent) ?? []).map(({ id, page, title }) =>
      entry({ added: true, label: title, target: `Page ${numberOf(page)}, new`, value: id }, added(id)),
    );
  }
  function numberOf(page: string): number {
    return file.pages.findIndex(({ id }) => id === page) + 1;
  }
  function own(bookmarks: readonly Bookmark[]): Entry[] {
    return bookmarks.map(({ children, id, target, title }) =>
      entry({ added: false, label: title || "Untitled", target: targetName(target), value: id }, [
        ...own(children),
        ...added(id),
      ]),
    );
  }
  return [...own(outlineOf(file)), ...added(null)];
}

function entry(found: Omit<Entry, "children">, children: Entry[]): Entry {
  return { ...found, ...(children.length > 0 && { children }) } as Entry;
}

/** The ids of the bookmarks of `file` shown open: as they are in it. */
export function openIn(file: DeskFile): string[] {
  function open(bookmarks: readonly Bookmark[]): string[] {
    return bookmarks.flatMap((bookmark) => [...(bookmark.open ? [bookmark.id] : []), ...open(bookmark.children)]);
  }
  return open(outlineOf(file));
}

function allIn(entries: readonly Entry[]): Entry[] {
  return entries.flatMap((found) => [found, ...allIn(found.children ?? [])]);
}

/** The entry whose `value` is `id`, wherever it is in `entries`. */
export function entryAt(entries: readonly Entry[], id: string | null): Entry | undefined {
  return allIn(entries).find(({ value }) => value === id);
}

/** `file` without the added bookmark `id` and those added under it. */
export function withoutBookmark(file: DeskFile, id: string): DeskFile {
  const gone = new Set([id]);
  for (let before = 0; before !== gone.size; ) {
    before = gone.size;
    for (const { id: found, parent } of file.bookmarks) {
      if (parent !== undefined && gone.has(parent)) {
        gone.add(found);
      }
    }
  }
  return { ...file, bookmarks: file.bookmarks.filter((bookmark) => !gone.has(bookmark.id)) };
}
