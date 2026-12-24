// Which kinds of field the editor lets the user fill.
import type { FieldInfo } from "starlightpdf";

/** Why no field of a kind can be filled; the library does not tell the states of a checkbox or a radio button. */
const NEVER: Partial<Readonly<Record<FieldInfo["kind"], string>>> = {
  Button: "A button has nothing to fill",
  Checkbox: "Ticking boxes is not implemented yet",
  Radio: "Choosing one of these is not implemented yet",
  Signature: "Signing is not implemented yet",
};
/** Why one the library cannot fill cannot be: its font, or how it lays out its text. */
export const UNFIT = "Filling this kind of field is not implemented yet";

/** Why no field of `kind` can be filled; null if some can. */
export function whyNever(kind: FieldInfo["kind"]): string | null {
  return NEVER[kind] ?? null;
}
