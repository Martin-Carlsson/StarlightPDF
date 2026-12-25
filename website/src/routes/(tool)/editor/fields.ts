// The form of a PDF. What a field takes, the library tells only by taking it: that is tried on a copy never saved.
import type { ResizeBox } from "@ui-sdk/core";
import type { Document, Field, FieldInfo, PdfError } from "starlightpdf";
import { type DeskFile, pristine } from "../desk/file.ts";
import { FORM, openSource, type PdfSource } from "../desk/source.ts";
import { loadLibrary, plainly } from "../library.ts";
import { named, refusedOf } from "../tools/characters.ts";
import { isButton, UNFIT, whyEmpty, whyNever } from "./fillable.ts";

/** The value of a checkbox or a radio group with none on (ISO 32000-2:2020, 12.7.5.2.3). */
const OFF = "Off";
const UNFILLED: ReadonlySet<PdfError["code"]> = new Set(["CapabilityMissing", "NotImplemented", "Unsupported"]);

export interface SourceField {
  /** Its number among the fields, from 0. */
  readonly at: number;
  /** Where it shows first; the library does not tell where else. */
  readonly box: ResizeBox;
  readonly choices: readonly string[];
  /** Whether it has scripts, which do not run here. */
  readonly computed: boolean;
  /** Whether it takes any text besides its choices. */
  readonly free: boolean;
  /** The page's index; null if it shows on none. */
  readonly index: number | null;
  readonly kind: FieldInfo["kind"];
  readonly label: string;
  /** Whether it takes several lines, or several choices. */
  readonly many: boolean;
  readonly required: boolean;
  readonly value: string;
  /** Why it cannot be filled; null if it can. */
  readonly why: string | null;
}

/** Whether `file`, of a PDF that had a form, is rebuilt without it as its pages have changed. */
export function lostForm(file: DeskFile): boolean {
  return (
    pristine(file) === null && file.pages.some(({ source }) => source.kind === "pdf" && source.loses.includes(FORM))
  );
}

/** Whether `value` has the checkbox or radio group `field` on; none is off, but for a state of the empty name. */
export function isOn({ choices }: SourceField, value: string): boolean {
  return value !== OFF && (value !== "" || choices.includes(value));
}

/** What to call the state `name` of a checkbox or a radio button, which may be empty. */
export function stateOf(name: string): string {
  return name || "No name";
}

/** The value that turns `field` off: its own if it is. */
export function offOf(field: SourceField): string {
  return isOn(field, field.value) ? OFF : field.value;
}

/** `text` with its line breaks as a browser has them. */
export function plain(text: string): string {
  return text.replace(/\r\n?/gu, "\n");
}

/** Whether `field` takes `value`, or how it refuses. */
async function tried(
  field: Field,
  value: string,
): Promise<{ readonly code: PdfError["code"]; readonly why: string } | null> {
  const library = await loadLibrary();
  try {
    await field.setValue({ value });
    return null;
  } catch (error) {
    if (error instanceof library.PdfError) {
      return { code: error.code, why: UNFILLED.has(error.code) ? UNFIT : plainly(error) };
    }
    throw error;
  }
}

async function fieldsOf(pdf: Document): Promise<Field[]> {
  return await Array.fromAsync(pdf.fields());
}

/** What `field` takes. */
async function takenBy(field: Field, info: FieldInfo): Promise<Pick<SourceField, "free" | "many" | "why">> {
  const { choices, kind, readOnly } = info;
  const never = whyNever(kind) ?? (readOnly ? "The form keeps it as it is" : null);
  if (never !== null) {
    return { free: false, many: false, why: never };
  }
  if (kind === "Text") {
    const refused = await tried(field, "");
    return { free: true, many: (await tried(field, "\n")) === null, why: refused?.why ?? null };
  }
  const [first, second] = choices;
  if (first === undefined) {
    const refused = isButton(kind) ? await tried(field, "Yes") : null;
    return { free: false, many: false, why: whyEmpty(kind, refused?.code ?? null) };
  }
  const refused = await tried(field, first);
  return {
    free: kind === "Dropdown" && (await tried(field, "")) === null,
    many: kind === "List" && second !== undefined && (await tried(field, `${first}\n${second}`)) === null,
    why: refused?.why ?? null,
  };
}

/** The fields of `source`. */
export async function readFields(source: PdfSource): Promise<SourceField[]> {
  const pdf = await openSource(source);
  try {
    const fields = await fieldsOf(pdf);
    // Before anything is tried.
    const infos: FieldInfo[] = [];
    for (const field of fields) {
      infos.push(await field.info());
    }
    const found: SourceField[] = [];
    for (const [at, field] of fields.entries()) {
      const info = infos[at];
      if (info) {
        const { calculationScript, choices, formatScript, height, kind, name, page, validationScript } = info;
        found.push({
          ...(await takenBy(field, info)),
          at,
          box: { height, width: info.width, x: info.x, y: info.y },
          // Some name the same twice.
          choices: [...new Set(choices)],
          computed: [calculationScript, formatScript, validationScript].some((script) => script !== ""),
          index: page,
          kind,
          label: info.tooltip || name || `Field ${at + 1}`,
          required: info.required,
          value: plain(info.value),
        });
      }
    }
    return found;
  } finally {
    await pdf.close();
  }
}

/** How many characters of `value` `field` takes, which does not take all. */
async function mostOf(field: Field, value: string): Promise<number> {
  const characters = [...value];
  let [taken, refused] = [0, characters.length];
  while (refused - taken > 1) {
    const middle = Math.floor((taken + refused) / 2);
    if ((await tried(field, characters.slice(0, middle).join(""))) === null) {
      taken = middle;
    } else {
      refused = middle;
    }
  }
  return taken;
}

/** Why the field `at` of `source`, which can be filled, does not take `value`; null if it does. */
export async function refusalOf(source: PdfSource, at: number, value: string): Promise<string | null> {
  const pdf = await openSource(source);
  try {
    const field = (await fieldsOf(pdf))[at];
    const refused = field && (await tried(field, value));
    if (!(field && refused)) {
      return null;
    }
    const { kind } = await field.info();
    if (refused.code === "InvalidArgument") {
      if (kind !== "Text") {
        return value === "" ? "It needs a choice" : "It does not take this";
      }
      const most = await mostOf(field, value);
      return `It takes at most ${most} ${most === 1 ? "character" : "characters"}`;
    }
    const lacking = await refusedOf(
      value,
      async (character) => (await tried(field, character))?.code !== "Unsupported",
    );
    return lacking.length > 0 ? `Its font does not have ${named(lacking)}` : refused.why;
  } finally {
    await pdf.close();
  }
}

/** Fills and deletes fields of `pdf` as `changes` say, by their numbers: null deletes. */
export async function fill(pdf: Document, changes: ReadonlyMap<number, string | null>): Promise<void> {
  const fields = await fieldsOf(pdf);
  const chosen = [...changes].flatMap(([at, value]) => {
    const field = fields[at];
    return field ? [{ field, value }] : [];
  });
  for (const { field, value } of chosen) {
    if (value !== null) {
      await field.setValue({ value });
    }
  }
  for (const { field, value } of chosen) {
    if (value === null) {
      await field.delete();
    }
  }
}
