// Whether filling a field that the library gives as empty only adds to a signed file: read from its objects
// (ISO 32000-2:2020, 12.7, 12.8), each field on its own.
import type { Document, FieldInfo, FieldKind } from "starlightpdf";
import { loadLibrary } from "../library.ts";
import { type Answer, catalogOf, dictionaryOf, entryOf, followed, has, itemsOf, orElse, resolved } from "../objects.ts";
import { type Dictionary, type Reference, type Token, tokensOf, Unreadable, type Value } from "../syntax.ts";

/** How many fields and widgets are read at most. */
const MOST = 1000;
/** The type of a field (12.7.4.1) of each kind. */
const TYPES: Readonly<Record<FieldKind, string>> = {
  Button: "Btn",
  Checkbox: "Btn",
  Dropdown: "Ch",
  List: "Ch",
  Radio: "Btn",
  Signature: "Sig",
  Text: "Tx",
};
/** What a widget looks like that shows no more than its frame (12.5.6.19). */
const FRAME: ReadonlySet<string> = new Set(["BC", "BG", "R"]);
/** The characters that are the same in PDFDocEncoding and Latin-1 (Annex D). */
const SAME = /^[ -~¡-¬®-ÿ]*$/u;
/** The start of a string in Unicode (7.9.2.2). */
const UNICODE = [
  ["\u00FE\u00FF", "utf-16be"],
  ["\u00EF\u00BB\u00BF", "utf-8"],
] as const;
const LATIN = new TextDecoder("latin1");
/** Operators that show no text, those that show it as only empty strings pass, and `re`, but no other path: it could. */
const HARMLESS: ReadonlySet<string> = new Set(
  "BMC EMC BT ET q Q cm re W W* n f F f* S s B B* b b* w J j M d g G rg RG k K Tc Tw Tz TL Tf Tr Ts Td TD Tm T* Tj TJ".split(
    " ",
  ),
);
/** What a form XObject has (7.3.8.2, 8.10.2), but for data in another file, a page of one, and what is not of its look. */
const PLAIN: ReadonlySet<string> = new Set(
  "BBox DecodeParms Filter FormType Group LastModified Length Matrix Resources Subtype Type".split(" "),
);
/** How many rectangles an appearance has at most: many could draw letters. */
const FEW = 4;

/** What a field has from those above it. */
interface Above {
  readonly name: string;
  readonly type: string | null;
  readonly value: Value | undefined;
}

interface Field {
  /** Whether it has no value and shows none. */
  readonly isEmpty: boolean;
  /** Whether it is a signature that locks fields. */
  readonly isLock: boolean;
  readonly name: string;
  readonly type: string;
}

/** The text of a text string (7.9.2.2). */
function textOf(value: Value | undefined): string {
  if (value?.kind !== "string") {
    throw new Unreadable();
  }
  const { text } = value;
  const [mark, encoding] = UNICODE.find(([start]) => text.startsWith(start)) ?? [];
  if (mark !== undefined) {
    return new TextDecoder(encoding).decode(Uint8Array.from(text.slice(mark.length), (one) => one.charCodeAt(0)));
  }
  if (!SAME.test(text)) {
    throw new Unreadable();
  }
  return text;
}

function showsNothing({ kind, text }: Token): boolean {
  return kind === "keyword"
    ? HARMLESS.has(text)
    : kind === "string"
      ? text === ""
      : kind !== "mark" || text.length === 1;
}

/** Whether the form XObject `look`, an appearance, surely shows no text. */
async function isBlank(pdf: Document, look: Value): Promise<boolean> {
  if (look.kind !== "reference") {
    return false;
  }
  const { at, value } = await followed(pdf, look);
  if (value.kind !== "dictionary" || ![...value.entries.keys()].every((key) => PLAIN.has(key))) {
    return false;
  }
  const { Sink } = await loadLibrary();
  const sink = await Sink.inMemory();
  try {
    await pdf.streamData(sink, { decode: true, id: at });
  } catch (error) {
    throw new Unreadable("", { cause: error });
  }
  const data = LATIN.decode(await sink.takeBytes());
  const tokens = tokensOf(data);
  // A comment would stay in the file.
  return !data.includes("%") && tokens.every(showsNothing) && tokens.filter(({ text }) => text === "re").length <= FEW;
}

/** Whether `widget`, of a field without a value, surely shows none. */
async function isBare(pdf: Document, widget: Dictionary, type: string): Promise<boolean> {
  if (type === "Btn") {
    const state = await entryOf(pdf, widget, "AS");
    return state === undefined || (state.kind === "name" && state.text === "Off");
  }
  if (has(widget, "MK")) {
    const { entries } = await dictionaryOf(pdf, widget.entries.get("MK"));
    if (![...entries.keys()].every((key) => FRAME.has(key))) {
      return false;
    }
  }
  if (!has(widget, "AP")) {
    return true;
  }
  const looks = await dictionaryOf(pdf, widget.entries.get("AP"));
  for (const look of looks.entries.values()) {
    if (!(await isBlank(pdf, look))) {
      return false;
    }
  }
  return true;
}

/** Whether `signature`, a signature dictionary, locks fields: `FieldMDP` does, `DocMDP` does not (12.8.2.2, 12.8.2.4). */
async function locks(pdf: Document, signature: Dictionary): Promise<boolean> {
  let found = false;
  for (const item of await itemsOf(pdf, signature, "Reference")) {
    const method = await entryOf(pdf, await dictionaryOf(pdf, item), "TransformMethod");
    if (method?.kind !== "name" || !["DocMDP", "FieldMDP"].includes(method.text)) {
      throw new Unreadable();
    }
    found ||= method.text === "FieldMDP";
  }
  return found;
}

/** Whether `value`, of a field of `type`, is one that the library gives too. */
async function isKnown(pdf: Document, value: Value, type: string): Promise<boolean> {
  if (type === "Btn") {
    return value.kind === "name" && value.text !== "";
  }
  const parts = value.kind === "array" && type === "Ch" ? value.items : [value];
  for (const part of parts) {
    const text = await resolved(pdf, part);
    if (text.kind !== "string" || text.text === "" || UNICODE.some(([mark]) => mark === text.text)) {
      return false;
    }
  }
  return parts.length > 0;
}

/** A form as it is read. */
class Form {
  readonly fields: Field[] = [];
  readonly #pdf: Document;
  readonly #seen = new Set<number>();

  constructor(pdf: Document) {
    this.#pdf = pdf;
  }

  /** Reads the field that `item` refers to, whose dictionary is `field`, and those below it. */
  async read(item: Reference, field: Dictionary, above: Above): Promise<void> {
    const pdf = this.#pdf;
    const part = textOf(await entryOf(pdf, field, "T"));
    const name = above.name === "" ? part : `${above.name}.${part}`;
    const given = await entryOf(pdf, field, "FT");
    if (given !== undefined && given.kind !== "name") {
      throw new Unreadable();
    }
    const type = given?.text ?? above.type;
    const value = (await entryOf(pdf, field, "V")) ?? above.value;
    const kids: (readonly [Reference, Dictionary])[] = [];
    for (const kid of await itemsOf(pdf, field, "Kids")) {
      kids.push(await this.enter(kid, item));
    }
    // A kid without a name is a widget of the field (12.7.4.2).
    if (kids.some(([, kid]) => has(kid, "T"))) {
      if (["AP", "RV"].some((key) => has(field, key))) {
        throw new Unreadable();
      }
      for (const [reference, kid] of kids) {
        await this.read(reference, kid, { name, type, value });
      }
      return;
    }
    const widgets = kids.map(([, kid]) => kid);
    if (type === null || widgets.some((kid) => ["FT", "I", "Kids", "RV", "V"].some((key) => has(kid, key)))) {
      throw new Unreadable();
    }
    const isLock =
      type === "Sig" &&
      value !== undefined &&
      (has(field, "Lock") || (await locks(pdf, await dictionaryOf(pdf, value))));
    this.fields.push({ isEmpty: await this.#isEmpty([field, ...widgets], type, value), isLock, name, type });
  }

  /** The dictionary that `item`, of `Fields` or of the `Kids` of `above`, refers to, for the first time. */
  async enter(item: Value, above: Reference | null): Promise<readonly [Reference, Dictionary]> {
    if (item.kind !== "reference" || this.#seen.has(item.number) || this.#seen.size >= MOST) {
      throw new Unreadable();
    }
    this.#seen.add(item.number);
    const its = await dictionaryOf(this.#pdf, item);
    const parent = its.entries.get("Parent");
    if (above ? parent?.kind !== "reference" || parent.number !== above.number : has(its, "Parent")) {
      throw new Unreadable();
    }
    return [item, its];
  }

  /** Whether a field, the first of `widgets`, has no `value` and shows none; throws if that is not certain. */
  async #isEmpty(widgets: readonly Dictionary[], type: string, value: Value | undefined): Promise<boolean> {
    const pdf = this.#pdf;
    if (type === "Sig") {
      return value === undefined;
    }
    const isEmpty = value === undefined || (value.kind === "string" && value.text === "" && type !== "Btn");
    // Rich text, and the choices by number, are a value too (12.7.4.3, 12.7.5.4).
    if (
      isEmpty ? widgets.some((its) => ["I", "RV"].some((key) => has(its, key))) : !(await isKnown(pdf, value, type))
    ) {
      throw new Unreadable();
    }
    for (const widget of isEmpty ? widgets : []) {
      if (!(await isBare(pdf, widget, type))) {
        throw new Unreadable();
      }
    }
    return isEmpty;
  }
}

/** Whether the library gives `field` as it was read. */
function isSame(field: Field | undefined, { kind, name, value }: FieldInfo): boolean {
  return (
    field?.name === name && field.type === TYPES[kind] && (kind === "Signature" || field.isEmpty === (value === ""))
  );
}

async function read(pdf: Document): Promise<Answer> {
  const catalog = await catalogOf(pdf);
  const form = await dictionaryOf(pdf, catalog.entries.get("AcroForm"));
  // A form in XML has the values too (12.7.8).
  if (has(form, "XFA")) {
    return "unknown";
  }
  const found = new Form(pdf);
  for (const item of await itemsOf(pdf, form, "Fields")) {
    await found.read(...(await found.enter(item, null)), { name: "", type: null, value: undefined });
  }
  // What signatures permit, also those of no field (12.8.6).
  const permissions = has(catalog, "Perms") ? await dictionaryOf(pdf, catalog.entries.get("Perms")) : null;
  let isLocked = found.fields.some(({ isLock }) => isLock);
  for (const signature of permissions?.entries.values() ?? []) {
    isLocked ||= await locks(pdf, await dictionaryOf(pdf, signature));
  }
  if (isLocked) {
    return "no";
  }
  const given: FieldInfo[] = [];
  for await (const field of pdf.fields()) {
    given.push(await field.info());
  }
  const { fields } = found;
  // Fields of the same name share their value (12.7.4.2).
  const isOne = new Set(fields.map(({ name }) => name)).size === fields.length;
  return isOne && given.length === fields.length && given.every((one, index) => isSame(fields[index], one))
    ? "yes"
    : "unknown";
}

/** Whether each field that the library gives as empty has no value, shows none and is not locked. */
export async function canFill(pdf: Document): Promise<Answer> {
  return await orElse(read(pdf), "unknown");
}
