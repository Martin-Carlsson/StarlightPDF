// Which kinds of field the editor lets the user fill.
import type { FieldInfo } from "starlightpdf";

const LATER = "Not implemented yet";
/** Why no field of a kind can be filled; the library does not tell the states of a checkbox or a radio button. */
const NEVER: Partial<Readonly<Record<FieldInfo["kind"], string>>> = {
  Button: "A button has nothing to fill",
  Checkbox: LATER,
  Radio: LATER,
  Signature: LATER,
};

/** Why no field of `kind` can be filled; null if some can. */
export function whyNever(kind: FieldInfo["kind"]): string | null {
  return NEVER[kind] ?? null;
}
