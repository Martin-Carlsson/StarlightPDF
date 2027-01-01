// What the editor shows and what is put on pages while it is open, until that is applied; and its own undo.
import { announce, createUndoStack } from "@ui-sdk/core";
import type { TextSpan } from "starlightpdf";
import { desk } from "../desk/desk.svelte.ts";
import { type DeskFile, type PageRef, pdfsOf, pristine, sizeOf } from "../desk/file.ts";
import { counted } from "../desk/names.ts";
import type { PdfSource } from "../desk/source.ts";
import { plainly, type Size } from "../library.ts";
import { lowered } from "../parts/annotations.ts";
import { named } from "../tools/characters.ts";
import type { Boxes } from "./board.ts";
import {
  boxed,
  type Content,
  contentOf,
  type Edit,
  type EditOf,
  isAnnotation,
  isDrawn,
  type MarkingLook,
  NOTE,
  nearestTo,
  nounOf,
  type RetypeContent,
  type ShapeLook,
  sameContent,
  type TextLook,
  thinned,
} from "./edits.ts";
import { plain, readFields, refusalOf, type SourceField, shutForm } from "./fields.ts";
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
import { addressOf, movedTarget, targetOf } from "./links.ts";
import { type NoteChange, readNotes, type SourceNote, type SourceNotes } from "./notes.ts";
import { type PageWork, readMarks, readSheets, type SourceMarks } from "./pdf.ts";
import {
  fontAt,
  NO_TEXT,
  type PageText,
  type Retype,
  readText,
  spansOf,
  type Tried,
  tryRetypes,
  whyFixed,
} from "./retype.ts";
import { Shelf } from "./shelf.svelte.ts";
import { type Layout, lackingIn, layOut } from "./typeset.ts";
import { markedIn, NO_WORDS, type PageWords, rangeOf, readWords } from "./words.ts";

export type Mode = "crop" | "draw" | "forms" | "hand" | "highlight" | "link" | "note" | "redact" | "retype" | "text";

export type { Edit } from "./edits.ts";

/** An edit and where it is listed. */
export type Listed = Edit & {
  readonly file: DeskFile;
  /** The page's index. */
  readonly index: number;
  /** What it is called on its page. */
  readonly name: string;
  readonly ref: PageRef;
};

/** Something a file has already, on a page or, of a field, on none, that can change or go. */
interface Held {
  readonly box: Edit["box"];
  /** What it is to say, null to delete it; undefined while it stays as it is. */
  readonly change: string | null | undefined;
  readonly file: DeskFile;
  readonly id: string;
  /** The page's index. */
  readonly index: number | null;
  readonly name: string;
  /** The `id` of its page. */
  readonly page: string | null;
  /** What is wrong with `change`, as far as is known; null for nothing. */
  readonly problem: string | null;
}

/** An annotation a file already has. */
export interface HeldNote extends Held {
  /** Whether it goes with another that is to go. */
  readonly along: boolean;
  readonly note: SourceNote;
  /** What it says or leads to now; null for a page that is not in the file. */
  readonly text: string | null;
}

/** A field of the form of a file. */
export interface HeldField extends Held {
  readonly field: SourceField;
}

/** A paragraph of the page shown. */
interface HeldParagraph {
  /** Its number on its page, from 0. */
  readonly at: number;
  readonly box: Edit["box"];
  /** Of its edit too, which it has once something of it changed. */
  readonly id: string;
  /** What it says now. */
  readonly says: string;
  /** What it says in the file. */
  readonly text: string;
}

/** What is typed in place of the paragraphs of a page. */
interface RetypedPage {
  /** What tells it from all other. */
  readonly key: string;
  readonly ref: PageRef & { readonly source: PdfSource };
  readonly retypes: readonly Retype[];
}

/** How what is put on a page next looks. */
export interface Looks {
  readonly marking: MarkingLook;
  readonly note: { readonly color: string };
  readonly shape: ShapeLook;
  readonly text: TextLook;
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
  readonly changes: Changes;
  readonly edits: readonly Edit[];
  readonly files: readonly DeskFile[];
  readonly left: ReadonlySet<string>;
  readonly note: string;
  /** How often pages were turned or deleted. */
  readonly paged: number;
}

/** What becomes of what the files have already, by `id`: what it is to say, or null for nothing left of it. */
type Changes = ReadonlyMap<string, string | null>;

const STEPS = 100;
const FULL_TURN = 4;
/** How far off its page a text may be, in points, as places are rounded. */
const OVER = 0.01;
/** In points: how far what would be over another goes, right and down. */
const BESIDE = 12;
/** In points: of a text that is placed by a tap, and the least that is meant as its width. */
const [TEXT_WIDTH, LEAST_TEXT] = [200, 24];
/** Less both ways, in points, is no link that can be pressed. */
const LEAST_LINK = 4;
const LOOKS: Looks = {
  marking: { color: "#ffd400", markup: "Highlight" },
  note: { color: "#ffd400" },
  shape: { color: "#d92d20", fill: null, shape: "rectangle", width: 2 },
  text: { align: "Start", bold: false, color: "#000000", family: "Helvetica", italic: false, size: 12 },
};
/** What came of trying a `RetypedPage`. */
interface TriedPage {
  readonly key: string;
  /** By the numbers of the paragraphs. */
  readonly tried: ReadonlyMap<number, Tried>;
}

/** What the tools put on a page, or in place of what it has. */
export const PUTS = {
  draw: "shape",
  highlight: "marking",
  link: "link",
  note: "note",
  redact: "box",
  retype: "retype",
  text: "text",
} as const satisfies Partial<Readonly<Record<Mode, Edit["kind"]>>>;
/** Where edits are listed on their page, by kind; the others are between. */
const [FIRST, LAST]: readonly [Edit["kind"], Edit["kind"]] = ["box", "crop"];
/** The tools that show the annotations there are; one for links shows links alone. */
const NOTING: ReadonlySet<Mode> = new Set(["hand", "highlight", "link", "note"]);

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

/** Whether something is still to be typed into `content`. */
function isBlank(content: Content): boolean {
  return content.kind === "link"
    ? content.address === "" && content.leads === null
    : (content.kind === "text" || content.kind === "note") && content.text === "";
}

function wordsKey({ index, source }: PageRef): string {
  return `${source.id} ${index}`;
}

/** Of the same `source`, the same paragraph always. */
function paragraphId({ id, source }: PageRef, at: number): string {
  return `${id} ${source.id} paragraph ${at}`;
}

function isRetype(edit: Listed): edit is EditOf<"retype"> & Listed {
  return edit.kind === "retype";
}

function refusalKey(id: string, value: string): string {
  return `${id} ${value}`;
}

/** All that `ref` shows now. */
function shownOf(ref: PageRef): Edit["box"] {
  return { ...sizeOf(ref), x: 0, y: 0 };
}

/** `edits` with `box` as what `ref` is to show, or without if it does already. */
function withCrop(edits: readonly Edit[], ref: PageRef, box: Edit["box"]): Edit[] {
  const id = cropId(ref.id);
  const others = edits.filter((edit) => edit.id !== id);
  return sameBox(box, shownOf(ref)) ? others : [...others, { box, id, kind: "crop", page: ref.id, turns: 0 }];
}

/** `edits` with a number to tell those of a kind on their page apart, in the order they are listed. */
function numbered(edits: readonly Edit[]): (Edit & { readonly name: string })[] {
  const counts = new Map<string, number>();
  const found = edits.map((edit) => {
    const noun = nounOf(edit);
    const count = (counts.get(noun) ?? 0) + 1;
    counts.set(noun, count);
    return { ...edit, name: edit.kind === "crop" ? noun : `${noun} ${count}` };
  });
  return [
    ...found.filter(({ kind }) => kind === FIRST),
    ...found.filter(({ kind }) => kind !== FIRST && kind !== LAST),
    ...found.filter(({ kind }) => kind === LAST),
  ];
}

/** What tells apart how texts are laid out. */
function layoutKey({ align, bold, box, family, italic, size, text, turns }: EditOf<"text">): string {
  return JSON.stringify([align, bold, family, italic, size, text, turns % 2 === 0 ? box.width : box.height]);
}

/** What asks for the row of what `id` says, not for its text. */
export function rowOf(id: string): string {
  return `${id} row`;
}

function noteId({ id, source }: PageRef, { at }: SourceNote): string {
  return `${id} ${source.id} note ${at}`;
}

/** What `target` of a link of `source` is in `file`; null for a page that is not there. */
function leadsNow(target: string, { pages }: DeskFile, source: PageRef["source"]): string | null {
  // The library has it lead to the first of the copies of a page.
  return movedTarget(target, (page) => pages.findIndex((ref) => ref.source === source && ref.index === page - 1) + 1);
}

/** What `find` gives for the box of `edit` as when what it shows is upright, back on its page. */
function within({ box, ref, turns }: Listed, find: (upright: Edit["box"]) => Edit["box"]): Edit["box"] {
  const { height, width } = sizeOf(ref);
  const upright = turnedBox(box, { height, width }, FULL_TURN - turns);
  return turnedBox(find(upright), turns % 2 === 0 ? { height, width } : { height: width, width: height }, turns);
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
  /** What becomes of annotations and fields the files have. */
  changes: Changes = $state.raw(new Map());
  looks: Looks = $state.raw(LOOKS);
  /** The `id`s of the marks that stay as they are. */
  left: ReadonlySet<string> = $state.raw(new Set());
  /** The edit, annotation or field selected, by `id`. */
  selected: string | null = $state(null);
  /** The mark pointed out, by `id`. */
  marked: string | null = $state(null);
  /** The edit to focus once shown. */
  wanted: string | null = $state(null);
  /** That whose text is to be typed now, once that can be, by `id`. */
  asked: string | null = $state(null);
  /** Whether the edits are being applied. */
  applying = $state(false);
  /** What was put on a page since it opened. */
  placed: ReadonlySet<Edit["kind"]> = $state.raw(new Set());
  /** What just happened, for all to see. */
  said = $state("");
  /** The `id` of the page it opened on. */
  readonly start: string;
  /** By source. */
  #marks: ReadonlyMap<PdfSource, SourceMarks> = $state.raw(new Map());
  /** By source, as `readSheets`. */
  #sheets: ReadonlyMap<PdfSource, readonly Edit["box"][]> = $state.raw(new Map());
  readonly #notes = new Shelf<PdfSource, SourceNotes>();
  readonly #forms = new Shelf<PdfSource, { readonly fields: readonly SourceField[]; readonly why: string | null }>();
  /** By source and page. */
  readonly #words = new Shelf<string, PageWords>();
  /** By source and page. */
  readonly #texts = new Shelf<string, PageText>();
  /** Why the library refuses to edit paragraphs, by `id`; null for those it does not. */
  #refusedTexts: ReadonlyMap<string, string | null> = $state.raw(new Map());
  /** The try of a paragraph under way. */
  #refusing: Promise<void> | null = null;
  /** What came of what was typed in place of paragraphs when last tried, by the `id`s of their pages. */
  #triedTexts: ReadonlyMap<string, TriedPage> = $state.raw(new Map());
  #tryingText = false;
  /** By `layoutKey`. */
  readonly #layouts = new Shelf<string, Layout>();
  /** The last known of each text, by `id`, to show until the next is. */
  readonly #laid = new Map<string, Layout>();
  /** Why a field does not take a value, by both. */
  readonly #refusals = new Shelf<string, string | null>();
  #trying = false;
  /** Whether the first field that can be filled is to be shown. */
  #seeking: boolean;
  /** The number of the annotation of the page it opened on that is to be shown, until it is. */
  #noted: number | null;
  /** Places to point out on the page it opened on, while that is what it was. */
  readonly #pointed: { readonly boxes: readonly Edit["box"][]; readonly ref: PageRef } | null;
  #moment: Moment;
  readonly #stack: ReturnType<typeof createUndoStack<Moment>>;
  /** Counts the changes of `#stack`, which is not reactive. */
  #steps = $state(0);

  /** Whether `asked` is the row of what is selected. */
  readonly asksRow: boolean = $derived(this.selected !== null && this.asked === rowOf(this.selected));
  readonly file: DeskFile | undefined = $derived(desk.fileWith(this.page));
  readonly index: number = $derived(this.file?.pages.findIndex(({ id }) => id === this.page) ?? 0);
  readonly ref: PageRef | undefined = $derived(this.file?.pages[this.index]);
  /** The edits, in the order of the files. */
  readonly listed: readonly Listed[] = $derived.by(() => {
    const byPage = Map.groupBy(this.edits, ({ page }) => page);
    return desk.files.flatMap((file) =>
      file.pages.flatMap((ref, index) =>
        numbered(byPage.get(ref.id) ?? []).map((edit) => ({ ...edit, file, index, ref })),
      ),
    );
  });
  /** What is put on the page shown, in the order it is applied: its text, what is drawn, the boxes over it, then annotations. */
  readonly shown: readonly Listed[] = $derived.by(() => {
    const here = this.listed.filter(({ page }) => page === this.page).map((edit) => this.#laidOut(edit));
    return [
      ...here.filter(isRetype),
      ...here.filter(isDrawn),
      ...here.filter(({ kind }) => kind === "box"),
      ...here.filter(isAnnotation),
    ];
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
      return Object.fromEntries(
        [...this.paragraphs, ...this.shown.filter(({ kind }) => kind !== "retype"), ...this.held].map(({ box, id }) => [
          id,
          box,
        ]),
      );
    }
    return ref && sheet ? { [cropId(ref.id)]: shifted(crop?.box ?? shownOf(ref), { x: -sheet.x, y: -sheet.y }) } : {};
  });
  readonly chosen: Listed | undefined = $derived(
    this.mode === "crop" ? this.crop : this.shown.find(({ id }) => id === this.selected),
  );
  readonly #allNotes: readonly HeldNote[] = $derived(desk.files.flatMap((file) => this.#notesIn(file)));
  /** The annotations the files have, as far as they are read, but for those that go with another. */
  readonly notes: readonly HeldNote[] = $derived(this.#allNotes.filter(({ along }) => !along));
  /** Those of the page shown that the tool in hand shows. */
  readonly notesHere: readonly HeldNote[] = $derived(
    NOTING.has(this.mode)
      ? this.notes.filter(({ note, page }) => page === this.page && (note.kind === "Link") === (this.mode === "link"))
      : [],
  );
  /** The fields of the forms the files have, as far as they are read. */
  readonly fields: readonly HeldField[] = $derived(desk.files.flatMap((file) => this.#fieldsIn(file)));
  /** Those of the page shown, and those of its file that show on no page; null until they are read. */
  readonly fieldsHere: readonly HeldField[] | null = $derived.by(() => {
    const { file, mode } = this;
    const source = file && pristine(file);
    if (mode !== "forms" || !file) {
      return [];
    }
    return source && this.#forms.get(source) === undefined
      ? null
      : this.fields.filter((field) => field.file === file && (field.page ?? this.page) === this.page);
  });
  /** Why the file shown has no field to show; null if it may have. */
  readonly unformed: string | null = $derived.by(() => {
    const { file } = this;
    const source = file && pristine(file);
    return source
      ? (this.#forms.get(source)?.why ?? null)
      : file && shutForm(file)
        ? "Its pages have changed, so its form cannot be filled here."
        : null;
  });
  /** Whether some annotations of the page shown cannot be, as they cannot be read. */
  readonly unnoted: boolean = $derived(
    NOTING.has(this.mode) && this.ref?.source.kind === "pdf" && this.#notes.get(this.ref.source)?.whole === false,
  );
  /** What the page shown has already and shows. */
  readonly held: readonly Held[] = $derived(
    [...this.notesHere, ...(this.fieldsHere ?? [])].filter(({ change, page }) => page !== null && change !== null),
  );
  /** What the page shown has that is to go. */
  readonly going: readonly (HeldField | HeldNote)[] = $derived([
    ...this.#allNotes.filter(({ along, change, page }) => page === this.page && (along || change === null)),
    ...this.fields.filter(({ change, page }) => page === this.page && change === null),
  ]);
  /** What the files have already that is to change or go. */
  readonly amended: readonly (HeldField | HeldNote)[] = $derived(
    [...this.notes, ...this.fields].filter(({ change }) => change !== undefined),
  );
  /** Whether something is filled in that goes with the form once a page of the file does. */
  readonly filled: boolean = $derived(this.amended.some((held) => "field" in held && held.file === this.file));
  /** How many edits there are. */
  readonly count: number = $derived(this.edits.length + this.amended.length);
  /** The places to point out on the page shown. */
  readonly pointed: readonly Edit["box"][] = $derived.by(() => {
    const [was, { ref }] = [this.#pointed, this];
    return was && ref?.id === was.ref.id && ref.source === was.ref.source
      ? was.boxes.map((box) => turnedBox(box, sizeOf(was.ref), (ref.turns - was.ref.turns + FULL_TURN) % FULL_TURN))
      : [];
  });
  /** The words of the page shown; undefined until they are read. */
  readonly wordsHere: PageWords | undefined = $derived(
    this.ref && (this.ref.source.kind === "pdf" ? this.#words.get(wordsKey(this.ref)) : NO_WORDS),
  );
  /** The text of the page shown, null while it is not to be edited; undefined until it is read. */
  readonly textHere: PageText | null | undefined = $derived.by(() => {
    const { mode, ref } = this;
    if (mode !== "retype" || !ref) {
      return null;
    }
    return ref.source.kind === "pdf" ? this.#texts.get(wordsKey(ref)) : NO_TEXT;
  });
  /** The paragraphs of the page shown, while they can be edited. */
  readonly paragraphs: readonly HeldParagraph[] = $derived.by(() => {
    const { ref, textHere } = this;
    if (!(ref && textHere)) {
      return [];
    }
    const says = new Map(this.edits.flatMap((edit) => (edit.kind === "retype" ? [[edit.id, edit.text] as const] : [])));
    const size: Size = ref.source.sizes[ref.index] ?? { height: 1, width: 1 };
    return textHere.paragraphs.map(({ box, text }, at) => {
      const id = paragraphId(ref, at);
      return { at, box: turnedBox(box, size, ref.turns), id, says: says.get(id) ?? text, text };
    });
  });
  /** The paragraph selected, once the library is known to edit it. */
  readonly paragraph: HeldParagraph | undefined = $derived(
    this.paragraphs.find(({ id }) => id === this.selected && this.#refusedTexts.get(id) === null),
  );
  /** How that looks in the file. */
  readonly spans: readonly TextSpan[] = $derived(
    this.paragraph && this.textHere ? spansOf(this.textHere, this.paragraph.at) : [],
  );
  /** By the `id`s of the pages. */
  readonly #retyped: ReadonlyMap<string, RetypedPage> = $derived.by(() => {
    const byPage = Map.groupBy(this.listed.filter(isRetype), ({ ref }) => ref);
    return new Map(
      [...byPage].flatMap(([ref, edits]) => {
        const { source } = ref;
        if (source.kind !== "pdf") {
          return [];
        }
        const retypes = edits.map(({ at, box, color, fallback, font, fontSize, kind, text }) => ({
          at,
          box: turnedBox(box, sizeOf(ref), FULL_TURN - ref.turns),
          fallback,
          kind,
          text,
          ...(color !== undefined && { color }),
          ...(font !== undefined && { font }),
          ...(fontSize !== undefined && { fontSize }),
        }));
        return [[ref.id, { key: `${wordsKey(ref)} ${JSON.stringify(retypes)}`, ref: { ...ref, source }, retypes }]];
      }),
    );
  });
  /** What is typed in place of the paragraphs of the page shown, whatever its turns. */
  readonly retypesHere: readonly Retype[] = $derived(this.#retyped.get(this.page)?.retypes ?? []);
  /** The pages whose text is edited as was not tried yet. */
  readonly #untriedTexts: readonly RetypedPage[] = $derived(
    [...this.#retyped.values()].filter(({ key, ref }) => this.#triedTexts.get(ref.id)?.key !== key),
  );
  /** What is filled in and not tried yet. */
  readonly #untried: readonly HeldField[] = $derived(
    this.fields.filter(
      ({ change, id }) => typeof change === "string" && this.#refusals.get(refusalKey(id, change)) === undefined,
    ),
  );
  /** Why the edits cannot be applied as they are; null if they can. */
  readonly problem: string | null = $derived.by(() => {
    for (const edit of this.listed) {
      const problem = this.problemOf(edit);
      if (problem !== null) {
        return `Page ${edit.index + 1}, ${edit.name.toLowerCase()}: ${problem}`;
      }
    }
    const held = this.amended.find(({ problem }) => problem !== null);
    if (held) {
      return `${held.index === null ? "" : `Page ${held.index + 1}, `}${held.name}: ${held.problem}`;
    }
    if (this.#untriedTexts.length > 0) {
      return "Checking the text";
    }
    return this.#untried.length > 0 ? "Checking what is filled in" : null;
  });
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
        this.amended.some((held) => held.file === file) ||
        this.marks.some((mark) => mark.file === file && !mark.left) ||
        this.#lacking.includes(file),
    ),
  );

  /**
   * With `found`, places on `page` as it shows, it points them out; with `note`, it goes to the annotation of that number
   * on it; with `seeks`, to the first field to fill.
   */
  constructor(
    page: string,
    mode: Mode,
    {
      found = [],
      note = null,
      seeks = false,
    }: { found?: readonly Edit["box"][]; note?: number | null; seeks?: boolean } = {},
  ) {
    this.page = page;
    this.start = page;
    this.mode = mode;
    this.#seeking = seeks;
    this.#noted = note;
    this.#pointed = this.ref && found.length > 0 ? { boxes: found, ref: this.ref } : null;
    this.#moment = {
      at: page,
      changes: new Map(),
      edits: [],
      files: desk.files,
      left: new Set(),
      note: "",
      paged: 0,
    };
    this.#stack = createUndoStack(this.#moment, { limit: STEPS });
  }

  /** Reads what the tool in hand shows of the page, and what the edits need. */
  lookUp(): void {
    const { file, mode, ref } = this;
    const source = ref?.source.kind === "pdf" ? ref.source : null;
    if (source && NOTING.has(mode)) {
      this.#notes.load(source, async () => readNotes(source).catch(() => ({ notes: [], whole: false })));
    }
    if (source && ref && mode === "highlight") {
      this.#words.load(wordsKey(ref), async () => readWords(source, ref.index));
    }
    if (source && ref && mode === "retype") {
      this.#texts.load(wordsKey(ref), async () => readText(source, ref.index));
    }
    const form = mode === "forms" && file ? pristine(file) : null;
    if (form) {
      this.#forms.load(form, async () =>
        readFields(form).then(
          (fields) => ({ fields, why: null }),
          (error) => ({ fields: [], why: `The form cannot be read: ${plainly(error)}` }),
        ),
      );
    }
    for (const edit of this.edits) {
      if (edit.kind === "text" && edit.text !== "" && lackingIn(edit.text).length === 0) {
        const { height, width } = edit.box;
        this.#layouts.load(layoutKey(edit), async () => layOut(edit, edit.turns % 2 === 0 ? width : height));
      }
    }
    this.#tryNext();
    this.#tryNextText();
    this.#seek();
  }

  /** As `#tryNext`, what is typed in place of paragraphs, a page at a time. */
  async #tryNextText(): Promise<void> {
    const [next] = this.#untriedTexts;
    if (next && !this.#tryingText) {
      const { key, ref, retypes } = next;
      this.#tryingText = true;
      const tried = await tryRetypes(ref.source, ref.index, retypes);
      this.#triedTexts = new Map([...this.#triedTexts, [ref.id, { key, tried }]]);
      this.#tryingText = false;
      await this.#tryNextText();
    }
  }

  /** Tries what is filled in, a field at a time, so that only the last of what is typed fast is. */
  async #tryNext(): Promise<void> {
    const [next] = this.#untried;
    const source = next && pristine(next.file);
    if (source && typeof next.change === "string" && !this.#trying) {
      const { change, field, id } = next;
      this.#trying = true;
      await this.#refusals.load(refusalKey(id, change), async () =>
        refusalOf(source, field.at, change).catch((error) => plainly(error)),
      );
      this.#trying = false;
      // More may have come while none could start.
      await this.#tryNext();
    }
  }

  /** Shows the annotation asked for, or the first field that can be filled, once they are known. */
  #seek(): void {
    const noted = this.#noted === null ? undefined : this.notesHere.find(({ note }) => note.at === this.#noted);
    if (noted && this.page === this.start) {
      this.#noted = null;
      this.selected = noted.id;
      this.asked = rowOf(noted.id);
    }
    if (this.#seeking && this.fieldsHere !== null) {
      this.#seeking = false;
      const first = this.fields.find(({ field, page }) => field.why === null && page !== null);
      if (first) {
        this.ask(first);
      }
    }
  }

  /** The text laid out as it is drawn, whose height only the library knows. */
  layoutOf(edit: Edit): Layout | undefined {
    if (edit.kind !== "text" || edit.text === "") {
      return;
    }
    const found = this.#layouts.get(layoutKey(edit));
    if (found) {
      this.#laid.set(edit.id, found);
    }
    return found ?? this.#laid.get(edit.id);
  }

  /** `edit` with the box of what it shows: a text is as high as its lines. */
  #laidOut(edit: Listed): Listed {
    const layout = this.layoutOf(edit);
    return layout ? { ...edit, box: within(edit, (box) => ({ ...box, height: layout.height })) } : edit;
  }

  /** Whether some of what the text `edit` draws is off its page. */
  isOver(edit: Listed): boolean {
    const layout = this.layoutOf(edit);
    if (!layout) {
      return false;
    }
    const { height, width, x, y } = within(edit, (box) => shifted(layout.drawn, box));
    const size = sizeOf(edit.ref);
    return x < -OVER || y < -OVER || x + width > size.width + OVER || y + height > size.height + OVER;
  }

  /** What is wrong with `edit`, so that it cannot be applied; null for nothing. */
  problemOf(edit: Edit): string | null {
    if (edit.kind === "text") {
      const lacking = lackingIn(edit.text);
      if (lacking.length > 0) {
        return `The fonts do not have ${named(lacking)}`;
      }
      return edit.text.trim() === "" ? "Type its text" : (this.#layouts.get(layoutKey(edit))?.why ?? null);
    }
    if (edit.kind === "retype") {
      return this.triedOf(edit)?.problem ?? null;
    }
    if (edit.kind === "note") {
      return edit.text.trim() === "" ? "Type its text" : null;
    }
    if (edit.kind === "link") {
      if (edit.leads !== null) {
        return desk.fileWith(edit.leads) === desk.fileWith(edit.page) ? null : "The page it leads to is gone";
      }
      const found = addressOf(edit.address);
      return "why" in found ? found.why : null;
    }
    return null;
  }

  /** What came of the text of a paragraph; undefined until it is tried. */
  triedOf({ at, page }: EditOf<"retype">): Tried | undefined {
    const last = this.#triedTexts.get(page);
    return last?.key === this.#retyped.get(page)?.key ? last?.tried.get(at) : undefined;
  }

  #notesIn(file: DeskFile): HeldNote[] {
    return file.pages.flatMap((ref, index) => {
      const { id: page, index: from, source, turns } = ref;
      const size: Size = source.sizes[from] ?? { height: 1, width: 1 };
      const found = source.kind === "pdf" ? (this.#notes.get(source)?.notes ?? []) : [];
      const here = found.filter((note) => note.index === from);
      // The replies go with what they are to.
      const along = new Set(here.flatMap((note) => (this.changes.get(noteId(ref, note)) === null ? note.replies : [])));
      return here.map((note) => {
        const id = noteId(ref, note);
        const change = this.changes.get(id);
        const target = note.kind === "Link" && change ? targetOf(change, file.pages.length) : null;
        return {
          along: along.has(note.at),
          box: turnedBox(note.box, size, turns),
          change,
          file,
          id,
          index,
          name: note.name,
          note,
          page,
          text: note.kind === "Link" ? leadsNow(note.text, file, source) : note.text,
          problem:
            target && "why" in target ? target.why : note.kind === "Link" && change === "" ? "Enter an address" : null,
        };
      });
    });
  }

  #fieldsIn(file: DeskFile): HeldField[] {
    const source = pristine(file);
    return (source ? (this.#forms.get(source)?.fields ?? []) : []).map((field) => {
      const ref = field.index === null ? undefined : file.pages[field.index];
      const id = `${file.id} ${source?.id} field ${field.at}`;
      const change = this.changes.get(id);
      return {
        box: ref ? turnedBox(field.box, source?.sizes[ref.index] ?? field.box, ref.turns) : field.box,
        change,
        field,
        file,
        id,
        index: field.index,
        name: field.label,
        page: ref?.id ?? null,
        problem: typeof change === "string" ? (this.#refusals.get(refusalKey(id, change)) ?? null) : null,
      };
    });
  }

  /** What is to become of the annotations of `file`. */
  notesOf(file: DeskFile): NoteChange[] {
    return this.notes.flatMap(({ change, file: its, index, note }) => {
      if (its !== file || change === undefined || index === null) {
        return [];
      }
      const target = note.kind === "Link" && change !== null ? targetOf(change, file.pages.length) : null;
      return [{ at: note.at, change: target && "target" in target ? target.target : change, index, kind: note.kind }];
    });
  }

  /** What is to become of the fields of `file`, by their numbers. */
  fieldsOf(file: DeskFile): Map<number, string | null> {
    return new Map(
      this.fields.flatMap(({ change, field, file: its }) =>
        its === file && change !== undefined ? [[field.at, change] as const] : [],
      ),
    );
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
    const crops = mode !== this.mode && (mode === "crop" || this.mode === "crop");
    // What it puts there next is told in place of what is selected.
    const puts = mode in PUTS ? PUTS[mode as keyof typeof PUTS] : this.chosen?.kind;
    const others = mode !== this.mode && this.chosen?.kind !== puts;
    this.mode = mode;
    if (crops || others || this.boxes[this.selected ?? ""] === undefined) {
      this.selected = null;
    }
  }

  /** Takes up the tool that `kind` takes. */
  #takeUpFor(kind: Edit["kind"]): void {
    if (kind === "retype") {
      this.use("retype");
    } else if ((kind === "crop") !== (this.mode === "crop")) {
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
    const { changes, edits, left } = this;
    this.#moment = { at, changes, edits, files: desk.files, left, note, paged: this.#moment.paged + paged };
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
    this.changes = this.#moment.changes;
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
    this.selected = this.boxes[this.selected ?? ""] === undefined ? null : this.selected;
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
    if (kind === "retype") {
      // To focus a paragraph does not select it.
      this.selected = id;
    }
    this.marked = null;
    this.wanted = id;
  }

  /** Shows what a file has already, with the tool that shows it, and has its text typed unless it is to go. */
  ask(held: HeldField | HeldNote): void {
    const { change, id, name, page } = held;
    if (page !== null && page !== this.page) {
      this.show(page);
    }
    if ("field" in held) {
      this.use("forms");
    } else if ((held.note.kind === "Link") !== (this.mode === "link") || !NOTING.has(this.mode)) {
      this.use(held.note.kind === "Link" ? "link" : "hand");
    }
    this.marked = null;
    if (change !== null) {
      this.selected = id;
      this.asked = id;
    }
    announce(name);
  }

  /** Selects an edit or a paragraph of the page shown and has it typed in, if it says anything. */
  open(id: string): void {
    const paragraph = this.paragraphs.find((other) => other.id === id);
    if (paragraph) {
      this.selected = id;
      this.said = "";
      this.#openText(paragraph);
      return;
    }
    const edit = this.shown.find((other) => other.id === id);
    this.selected = id;
    if (edit && (edit.kind === "link" ? edit.leads === null : "text" in edit)) {
      this.asked = id;
    }
  }

  /** Has a paragraph typed in if the library edits it, else says why not. */
  async #openText(paragraph: HeldParagraph): Promise<void> {
    const { id, says } = paragraph;
    while (this.#refusing) {
      await this.#refusing;
    }
    if (this.selected === id && !this.#refusedTexts.has(id)) {
      this.#refusing = this.#tryParagraph(paragraph);
      await this.#refusing;
      this.#refusing = null;
    }
    const refused = this.#refusedTexts.get(id);
    if (this.selected !== id) {
      // Another was selected meanwhile.
      return;
    }
    if (refused) {
      this.said = refused;
      return;
    }
    this.placed = new Set([...this.placed, "retype"]);
    this.asked = id;
    announce(`Editing ${says}`);
  }

  async #tryParagraph({ at, id, text }: HeldParagraph): Promise<void> {
    const { ref, textHere } = this;
    const box = textHere?.paragraphs[at]?.box;
    if (ref?.source.kind === "pdf" && box) {
      const refused = await whyFixed(ref.source, ref.index, { at, box, text });
      this.#refusedTexts = new Map([...this.#refusedTexts, [id, refused]]);
    }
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
    const edit = this.edits.find((other) => other.id === id);
    return edit ? nounOf(edit).toLowerCase() : "box";
  }

  /**
   * Takes `boxes` as those of the page shown, one of them drawn along `trace` if it is new; changes `typed` by keys in a
   * row are one step. Gives whether anything came of it.
   */
  update(boxes: Boxes, typed: boolean, trace: readonly Point[] = []): boolean {
    const { ref, sheet } = this;
    if (this.mode === "crop") {
      const box = ref && boxes[cropId(ref.id)];
      if (box && sheet) {
        this.#cropTo(ref, shifted(box, sheet), typed);
      }
      return true;
    }
    const [changed] = Object.entries(boxes).filter(([key, now]) => this.boxes[key] !== now);
    if (!changed) {
      return false;
    }
    const [id, box] = changed;
    const before = this.edits.find((edit) => edit.id === id);
    if (!before) {
      return this.#draw(id, box, trace);
    }
    const next = before.kind === "note" ? { ...box, height: NOTE, width: NOTE } : box;
    if (sameBox(before.box, next)) {
      return false;
    }
    this.edits = this.edits.map((edit) => (edit.id === id ? { ...edit, box: next } : edit));
    this.#record(`${this.#nameOf(id)} ${sameSize(before.box, next) ? "moved" : "resized"}`, typed ? { group: id } : {});
    return true;
  }

  /** Puts what the tool in hand draws on the page shown, in `box` or along `trace`; gives whether it did. */
  #draw(id: string, box: Edit["box"], trace: readonly Point[]): boolean {
    const { looks, mode, ref } = this;
    if (!ref) {
      return false;
    }
    if (mode === "highlight") {
      const [from, to] = [trace[0], trace.at(-1)];
      return from !== undefined && to !== undefined && this.#mark(id, from, to);
    }
    if (mode === "text") {
      const { size } = looks.text;
      const width = box.width < LEAST_TEXT ? TEXT_WIDTH : box.width;
      this.#put({ ...looks.text, kind: "text", text: "" }, { box: { ...box, width }, id }, ref);
      return size > 0;
    }
    if (mode === "link") {
      if (Math.max(box.height, box.width) < LEAST_LINK) {
        this.said = "Drag a box where the link goes.";
        return false;
      }
      this.#put({ address: "", kind: "link", leads: null }, { box, id }, ref);
      return true;
    }
    if (mode === "note") {
      this.#place(trace[0] ?? box, ref);
      return true;
    }
    if (mode === "draw") {
      const { shape } = looks.shape;
      const [from, to] = [trace[0] ?? box, trace.at(-1) ?? box];
      const way = shape === "pen" ? thinned(trace) : [from, to];
      const drawn = shape === "line" || shape === "pen" ? boxed(way, sizeOf(ref)) : { box, fractions: [] };
      this.#put({ ...looks.shape, kind: "shape", points: drawn.fractions }, { box: drawn.box, id }, ref);
      return true;
    }
    this.#put({ kind: "box" }, { box, id }, ref);
    return true;
  }

  /** What would be marked from `from` to `to`, points of the page shown; null for nothing. */
  marking(from: Point, to: Point): Pick<EditOf<"marking">, "box" | "quads" | "quote" | "range"> | null {
    const { ref, wordsHere } = this;
    if (!(ref && wordsHere)) {
      return null;
    }
    const size = sizeOf(ref);
    // The words are where the page shows them unturned.
    const range = rangeOf(
      wordsHere.words,
      turnedPoint(from, size, FULL_TURN - ref.turns),
      turnedPoint(to, size, FULL_TURN - ref.turns),
    );
    return range && this.#marked(ref, wordsHere, range);
  }

  #marked(ref: PageRef, { words }: PageWords, range: readonly [first: number, last: number]) {
    const size: Size = ref.source.sizes[ref.index] ?? { height: 1, width: 1 };
    const { quads, quote } = markedIn(words, range);
    const corners = quads.map((quad) => quad.map((corner) => turnedPoint(corner, size, ref.turns)));
    const { box, fractions } = boxed(corners.flat(), sizeOf(ref));
    const count = corners[0]?.length ?? 0;
    return { box, quads: corners.map((_, at) => fractions.slice(at * count, (at + 1) * count)), quote, range };
  }

  /** Marks the words from `from` to `to`; gives whether there are any. */
  #mark(id: string, from: Point, to: Point): boolean {
    const found = this.marking(from, to);
    const { ref, wordsHere } = this;
    if (!(found && ref)) {
      this.said = wordsHere ? `${wordsHere.why ?? "There is no text there"}.` : "Still reading the text of the page.";
      return false;
    }
    const { box, ...marked } = found;
    this.#put({ ...this.looks.marking, ...marked, kind: "marking", text: "" }, { box, id }, ref);
    return true;
  }

  /** What a tap at `point` of the page shown does with the tool in hand. */
  tap(point: Point): void {
    const { mode, ref } = this;
    if (!ref) {
      return;
    }
    const id = crypto.randomUUID();
    if (mode === "highlight") {
      if (this.#mark(id, point, point)) {
        this.wanted = id;
      }
    } else if (mode === "note" || mode === "text") {
      this.#place(point, ref);
    }
  }

  /** Adds what the tool in hand puts there around `middle` of the page shown. */
  place(middle: Point): void {
    const { mode, ref } = this;
    if (!ref) {
      return;
    }
    if (mode === "highlight") {
      // The nearest line, wherever it is.
      const { words = [] } = this.wordsHere ?? {};
      const [near] = words
        .map((word) => ({ x: word.x + word.width / 2, y: word.y + word.height / 2 }))
        .map((point) => turnedPoint(point, ref.source.sizes[ref.index] ?? { height: 1, width: 1 }, ref.turns))
        .toSorted(
          (one, other) =>
            Math.hypot(one.x - middle.x, one.y - middle.y) - Math.hypot(other.x - middle.x, other.y - middle.y),
        );
      const id = crypto.randomUUID();
      if (this.#mark(id, near ?? middle, near ?? middle)) {
        this.wanted = id;
      }
    } else {
      this.#place(middle, ref);
    }
  }

  #place({ x, y }: Point, ref: PageRef): void {
    const { looks, mode, page } = this;
    const { width: room } = sizeOf(ref);
    if (mode === "note") {
      const box = { height: NOTE, width: NOTE, x: x - NOTE / 2, y: y - NOTE / 2 };
      this.add(page, fitted(box, sizeOf(ref)), { ...looks.note, kind: "note", text: "" });
    } else if (mode === "text") {
      const height = looks.text.size;
      const box = { height, width: Math.min(TEXT_WIDTH, Math.max(LEAST_TEXT, room - x)), x, y: y - height / 2 };
      this.add(page, fitted(box, sizeOf(ref)), { ...looks.text, kind: "text", text: "" });
    }
  }

  /** Has `edit` look or say otherwise; changes of the same in a row are one step. */
  change(edit: Edit, how: Partial<Omit<Content, "kind">> & Readonly<Record<string, unknown>>): void {
    const [key = ""] = Object.keys(how);
    this.edits = this.edits.map((other) => (other.id === edit.id ? ({ ...other, ...how } as Edit) : other));
    this.#record(`${this.#nameOf(edit.id)} changed`, { at: edit.page, group: `${edit.id} ${key}` });
  }

  /** Has a paragraph say or look otherwise, as an edit while it does; changes of the same in a row are one step. */
  retype({ at, box, id, text }: HeldParagraph, how: Partial<Omit<RetypeContent, "at" | "fallback" | "kind">>): void {
    const { textHere } = this;
    if (this.applying || !textHere || !this.paragraphs.some((paragraph) => paragraph.id === id)) {
      // A font may be read only once it is gone.
      return;
    }
    const [key = ""] = Object.keys(how);
    const before = this.edits.find((edit) => edit.id === id && edit.kind === "retype") as EditOf<"retype"> | undefined;
    const next = {
      at,
      box,
      id,
      kind: "retype",
      page: this.page,
      text,
      turns: 0,
      ...before,
      ...how,
      fallback: nearestTo(fontAt(spansOf(textHere, at), text, how.text ?? before?.text ?? text)),
    } as EditOf<"retype">;
    const same = next.text === text && (next.color ?? next.font ?? next.fontSize) === undefined;
    const others = before ? this.edits : [...this.edits, next];
    this.edits = others.flatMap((edit) => (edit.id === id ? (same ? [] : [next]) : [edit]));
    this.#record("text edit changed", { group: `${id} ${key}` });
  }

  /** Has what is put there next look otherwise, and what is selected too if it is of that kind. */
  restyle<K extends keyof Looks>(kind: K, how: Partial<Looks[K]>): void {
    this.looks = { ...this.looks, [kind]: { ...this.looks[kind], ...how } };
    const { chosen } = this;
    if (chosen?.kind === kind) {
      this.change(chosen, how);
    }
  }

  /** Moves the marking `id` by words, or with `extends` its end; changes in a row are one step. */
  nudge(id: string, by: number, extend: boolean): void {
    const { ref, wordsHere } = this;
    const edit = this.edits.find((other) => other.id === id);
    if (!(ref && wordsHere && edit?.kind === "marking")) {
      return;
    }
    const [first, last] = edit.range;
    const most = wordsHere.words.length - 1;
    const range: [number, number] = extend ? [first, last + by] : [first + by, last + by];
    if (range[0] < 0 || range[1] > most || range[1] < range[0]) {
      return;
    }
    this.change(edit, { ...this.#marked(ref, wordsHere, range), turns: 0 });
  }

  /** Has what a file has already say `text`, or go for null, or stay as it was for undefined. */
  amend(held: HeldField | HeldNote, text: string | null | undefined): void {
    const { change, id, page } = held;
    const name = "note" in held ? lowered(held.name) : held.name;
    const was = plain("note" in held ? (held.text ?? "") : held.field.value);
    const next = text === was ? undefined : text;
    if (next !== change) {
      this.changes = new Map([
        ...[...this.changes].filter(([other]) => other !== id),
        ...(next === undefined ? [] : [[id, next] as const]),
      ]);
      const what = next === undefined ? "as it was" : next === null ? "deleted" : "changed";
      this.#record(`${name} ${what}`, {
        at: page ?? this.page,
        ...(typeof text === "string" && { group: id }),
      });
    }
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

  /** Puts `content` on the page `ref`, to be typed in or focused if that is shown. */
  #put(content: Content, { box, id, turns = 0 }: Pick<Edit, "box" | "id"> & { turns?: number }, ref: PageRef): void {
    const blank = isBlank(content);
    this.placed = new Set([...this.placed, content.kind]);
    this.edits = [
      // One left empty is taken for a slip.
      ...this.edits.filter((edit) => !(blank && edit.kind === content.kind && isBlank(edit))),
      { ...content, box, id, page: ref.id, turns } as Edit,
    ];
    if (ref.id === this.page) {
      if (blank) {
        this.selected = id;
        this.asked = id;
      } else {
        this.wanted = id;
      }
    }
    this.#record(`${nounOf(content).toLowerCase()} added`, { at: ref.id });
  }

  /** Adds an edit to `page`, unless it is gone. */
  add(page: string, box: Edit["box"], content: Content = { kind: "box" }, turns = 0): void {
    const ref = desk.fileWith(page)?.pages.find(({ id }) => id === page);
    if (ref) {
      this.#put(content, { box: this.#beside(box, ref), id: crypto.randomUUID(), turns }, ref);
    }
  }

  duplicate(edit: Edit): void {
    this.add(edit.page, edit.box, contentOf(edit), edit.turns);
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
      this.#record(`${nounOf(edit).toLowerCase()} repeated on ${counted(count, "page")}`);
    }
    this.said = count > 0 ? `Repeated on ${counted(count, "page")}` : "Already on those pages";
  }

  /** Puts a copy of `edit` on each of `pages` that lacks one; gives how many. */
  #copyTo(edit: Edit, pages: readonly PageRef[]): number {
    const { box, turns } = edit;
    const content = contentOf(edit);
    const made = pages.flatMap((ref) => {
      const fit = fitted(box, sizeOf(ref));
      const there = this.edits.some(
        (other) =>
          other.page === ref.id &&
          other.turns === turns &&
          sameBox(other.box, fit) &&
          sameContent(contentOf(other), content),
      );
      return there ? [] : [{ ...content, box: fit, id: crypto.randomUUID(), page: ref.id, turns } as Edit];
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
    this.changes = new Map();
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
    this.changes = new Map();
    this.left = left;
    this.selected = null;
    this.#record("edits applied");
  }
}
