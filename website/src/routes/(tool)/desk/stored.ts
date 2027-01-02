// The desk as text, to keep it on the device, and back. What is read may be anything.
import type { Optimization } from "starlightpdf";
import { keepReport, keptReports } from "../tools/repair/reports.svelte.ts";
import { type DeskFile, type Sealed, sourcesOf } from "./file.ts";
import { toldForms } from "./forms.svelte.ts";
import type { Bookmark } from "./outline.ts";
import { FORM, type PdfSource, type Source } from "./source.ts";

/** Of the text. Raise it when what is written changes: an earlier version is not read, and a newer one is left as it is. */
const VERSION = 3;
const TURNS = 4;

type Check<T> = (value: unknown) => value is T;
type Checked<C> = C extends Check<infer T> ? T : never;

function shape<const S extends Readonly<Record<string, Check<unknown>>>>(
  fields: S,
): Check<{ readonly [Key in keyof S]: Checked<S[Key]> }> {
  return (value): value is { readonly [Key in keyof S]: Checked<S[Key]> } =>
    typeof value === "object" &&
    value !== null &&
    Object.entries(fields).every(([key, check]) => check(Reflect.get(value, key)));
}

function list<T>(check: Check<T>): Check<readonly T[]> {
  return (value): value is readonly T[] => Array.isArray(value) && value.every(check);
}

function either<One, Other>(one: Check<One>, other: Check<Other>): Check<One | Other> {
  return (value): value is One | Other => one(value) || other(value);
}

function word<const T extends string>(...words: readonly T[]): Check<T> {
  return (value): value is T => words.some((known) => known === value);
}

function text(value: unknown): value is string {
  return typeof value === "string";
}

function flag(value: unknown): value is boolean {
  return typeof value === "boolean";
}

function none(value: unknown): value is null {
  return value === null;
}

function missing(value: unknown): value is undefined {
  return value === undefined;
}

function amount(value: unknown): value is number {
  return typeof value === "number" && Number.isFinite(value) && value >= 0;
}

function whole(value: unknown): value is number {
  return amount(value) && Number.isInteger(value);
}

function texts(value: unknown): value is Readonly<Record<string, string>> {
  return typeof value === "object" && value !== null && !Array.isArray(value) && Object.values(value).every(text);
}

// An unknown one fails the save it is for, and no more.
function optimization(value: unknown): value is Optimization {
  return text(value);
}

const BOOKMARK = shape({ bold: flag, color: text, id: text, italic: flag, open: flag, target: text, title: text });

function bookmark(value: unknown): value is Bookmark {
  return BOOKMARK(value) && list(bookmark)(Reflect.get(value, "children"));
}

const PROBLEMS = list(
  shape({
    clause: text,
    message: text,
    objectNumber: either(whole, none),
    offset: either(whole, none),
    page: either(whole, none),
  }),
);
const ORIGIN = { id: text, name: text, sizes: list(shape({ height: amount, width: amount })) };
/** `size` and `type` are of its bytes, which are kept beside the text. */
const BYTES = { size: whole, type: text };

const isSource = either(
  shape({ ...ORIGIN, kind: word("blank") }),
  either(
    shape({ ...ORIGIN, ...BYTES, kind: word("image") }),
    shape({
      ...ORIGIN,
      ...BYTES,
      // Not in what an earlier version of the page kept.
      addable: either(flag, missing),
      asks: flag,
      broken: flag,
      encrypted: flag,
      // Earlier `fillable`, which did not count tick boxes and radio buttons.
      fills: either(flag, missing),
      // Not in what an earlier version of the page kept, when a form was always among what it `loses`.
      formed: either(flag, missing),
      kind: word("pdf"),
      loses: list(text),
      moreProblems: whole,
      optimizations: either(list(optimization), none),
      outline: list(bookmark),
      problems: PROBLEMS,
      repaired: flag,
      report: either(shape({ complete: flag, dropped: whole, problems: PROBLEMS }), none),
      seal: either(shape({ id: text, size: whole }), none),
      signed: flag,
    }),
  ),
);

/** What was typed into a file. */
const TYPED = {
  bookmarks: list(shape({ id: text, page: text, parent: either(text, none), title: text })),
  info: texts,
};
const isTyped = shape(TYPED);
const isFile = shape({
  ...TYPED,
  before: either(whole, none),
  id: text,
  name: text,
  origin: either(text, none),
  pages: list(shape({ id: text, index: whole, paper: word("a4", "fit", "letter"), source: text, turns: whole })),
  rows: whole,
  sealed: either(shape({ key: text, source: text }), none),
  unlocked: flag,
});

const isDesk = shape({ files: Array.isArray, sources: Array.isArray, version: word(String(VERSION)) });

/** What is said of a PDF that is not open. */
const UNKNOWN = {
  addable: false,
  fillable: false,
  formed: false,
  loses: [],
  moreProblems: 0,
  outline: [],
  problems: [],
  signed: false,
} as const;

type StoredSource = Checked<typeof isSource>;
type StoredFile = Checked<typeof isFile>;
type StoredTyped = Checked<typeof isTyped>;
export type Typed = Pick<DeskFile, "bookmarks" | "info">;

/**
 * Field by field, so that no password is ever among them; nor, of a PDF that takes one, anything that it does not show
 * without: what is `Inside` is read again once it is open.
 */
function packSource(source: Source): StoredSource {
  const { id, name, sizes } = source;
  if (source.kind === "blank") {
    return { id, kind: "blank", name, sizes };
  }
  const { size, type } = source.blob;
  if (source.kind === "image") {
    return { id, kind: "image", name, size, sizes, type };
  }
  const { asks, broken, encrypted, optimizations, repaired, seal } = source;
  const { addable, fillable, formed, loses, moreProblems, outline, problems, signed } = asks ? UNKNOWN : source;
  return {
    addable,
    asks,
    broken,
    encrypted,
    fills: toldForms().get(id) ?? fillable ?? undefined,
    formed,
    id,
    kind: "pdf",
    loses,
    moreProblems,
    name,
    optimizations,
    outline,
    problems,
    repaired,
    report: asks ? null : (keptReports().get(id) ?? null),
    seal: seal && { id: seal.id, size: seal.blob.size },
    signed,
    size,
    sizes,
    type,
  };
}

function packTyped({ bookmarks, info }: Typed): StoredTyped {
  return { bookmarks: bookmarks.map(({ parent = null, ...added }) => ({ ...added, parent })), info };
}

function typedIn({ bookmarks, info }: StoredTyped): Typed {
  return {
    bookmarks: bookmarks.map(({ parent, ...added }) => (parent === null ? added : { ...added, parent })),
    info,
  };
}

/**
 * The PDF whose encryption protects what was typed into `file`: one that takes a password, and is open; null if there
 * is nothing typed, or nothing that it is to be kept from.
 */
export function sealerOf(file: DeskFile): PdfSource | null {
  const typed = file.bookmarks.length > 0 || Object.keys(file.info).length > 0;
  const asking = sourcesOf(file)
    .filter((source) => source.kind === "pdf")
    .filter(({ asks }) => asks);
  return (typed && (asking.find(({ password }) => password !== undefined) ?? asking[0])) || null;
}

/** What was typed into `files`, as text, by their ids. */
export function packAllTyped(files: readonly DeskFile[]): string {
  return JSON.stringify(Object.fromEntries(files.map((file) => [file.id, packTyped(file)])));
}

/** What `packAllTyped` gave as `packed`, by the ids of the files. */
export function unpackAllTyped(packed: string): ReadonlyMap<string, Typed> {
  const found: unknown = JSON.parse(packed);
  const entries = typeof found === "object" && found !== null ? Object.entries(found) : [];
  return new Map(entries.flatMap(([id, typed]) => (isTyped(typed) ? [[id, typedIn(typed)] as const] : [])));
}

/** What `file` is kept with: nothing typed, if that is in the seal of `sealer`. */
function outsideOf(file: DeskFile, sealer: PdfSource | null): { sealed: Sealed | null; typed: Typed } {
  return sealer
    ? { sealed: { key: file.id, source: sealer.id }, typed: { bookmarks: [], info: {} } }
    : { sealed: file.sealed ?? null, typed: file };
}

/** `files` as text, each with as many `rows` as its id has there, and what `sealerOf` gave when that was sealed. */
export function pack(
  files: readonly DeskFile[],
  rows: ReadonlyMap<string, number>,
  sealers: ReadonlyMap<DeskFile, PdfSource | null>,
): string {
  const sources = new Set(files.flatMap(sourcesOf));
  const stored = files.map((file): StoredFile => {
    const { before, id, name, origin, pages, unlocked } = file;
    const { sealed, typed } = outsideOf(file, sealers.get(file) ?? null);
    return {
      ...packTyped(typed),
      before,
      id,
      name,
      origin: origin?.id ?? null,
      pages: pages.map(({ source, ...page }) => ({ ...page, source: source.id })),
      rows: rows.get(id) ?? 1,
      sealed,
      unlocked,
    };
  });
  return JSON.stringify({ files: stored, sources: [...sources].map(packSource), version: String(VERSION) });
}

export interface Restored {
  readonly files: readonly DeskFile[];
  /** The names of the files that cannot be brought back. */
  readonly lost: readonly string[];
  readonly rows: ReadonlyMap<string, number>;
}

/** The source that `stored` was, its bytes got by `get`; null if they are not what they were. */
async function revive(stored: StoredSource, get: (id: string) => Promise<Blob | null>): Promise<Source | null> {
  if (stored.kind === "blank") {
    return stored;
  }
  const { size, type, ...source } = stored;
  const blob = await get(source.id);
  if (blob?.size !== size) {
    return null;
  }
  const bytes = blob.slice(0, size, type);
  if (source.kind === "image") {
    return { ...source, blob: bytes };
  }
  const { fills, report, seal, ...pdf } = source;
  const copy = seal && (await get(seal.id));
  const revived = {
    ...pdf,
    addable: pdf.addable ?? false,
    blob: bytes,
    fillable: fills ?? null,
    formed: pdf.formed ?? pdf.loses.includes(FORM),
    password: undefined,
    // One that is gone is told of once it is to be opened.
    seal: seal && { blob: copy ?? new Blob(), id: seal.id, text: null },
  };
  if (report) {
    keepReport(revived, report);
  }
  return revived;
}

/** The file that `stored` was; null if something of it is gone. */
function assembleFile(
  { rows: _, sealed, ...stored }: StoredFile,
  sources: ReadonlyMap<string, Source>,
): DeskFile | null {
  const pages = stored.pages.flatMap(({ source: id, ...page }) => {
    const source = sources.get(id);
    return source && page.index < source.sizes.length && page.turns < TURNS ? [{ ...page, source }] : [];
  });
  const origin = stored.origin === null ? null : sources.get(stored.origin);
  return pages.length === stored.pages.length && pages.length > 0 && (origin === null || origin?.kind === "pdf")
    ? {
        ...stored,
        ...typedIn(stored),
        origin,
        pages,
        ...(sealed && { sealed }),
      }
    : null;
}

/** What JSON `packed` is; undefined if it is none. */
function parsed(packed: string): unknown {
  try {
    return JSON.parse(packed);
  } catch {
    return undefined;
  }
}

/** Whether a newer version of the page gave `packed`. */
export function isNewer(packed: string): boolean {
  const desk = parsed(packed);
  return shape({ version: text })(desk) && Number(desk.version) > VERSION;
}

/** The desk in what `pack` gave, its bytes got by `get`; null if it cannot be read, or is of another version. */
export async function unpack(packed: string, get: (id: string) => Promise<Blob | null>): Promise<Restored | null> {
  const desk = parsed(packed);
  if (!isDesk(desk)) {
    return null;
  }
  const known = desk.sources.filter(isSource);
  const revived = await Promise.all(known.map(async (stored) => await revive(stored, get)));
  const sources = new Map(revived.flatMap((source) => (source ? [[source.id, source] as const] : [])));
  const files = new Map<string, DeskFile>();
  const rows = new Map<string, number>();
  const lost: string[] = [];
  for (const stored of desk.files) {
    const file = isFile(stored) ? assembleFile(stored, sources) : null;
    if (file && isFile(stored)) {
      files.set(file.id, file);
      rows.set(file.id, Math.max(1, stored.rows));
    } else {
      lost.push(shape({ name: text })(stored) ? stored.name : "a file");
    }
  }
  return { files: [...files.values()], lost, rows };
}
