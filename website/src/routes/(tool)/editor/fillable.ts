// Which kinds of field the editor lets the user fill.
import type { FieldInfo } from "starlightpdf";

/** Why no field of a kind can be filled. */
const NEVER: Partial<Readonly<Record<FieldInfo["kind"], string>>> = {
  Button: "A button has nothing to fill",
  Signature: "Signing is not implemented yet",
};
/** Why one the library cannot fill cannot be: its font, or how it lays out its text. */
export const UNFIT = "Filling this kind of field is not implemented yet";

/** Whether a field of `kind` is on or off, not filled with text. */
export function isButton(kind: FieldInfo["kind"]): boolean {
  return kind === "Checkbox" || kind === "Radio";
}

/** Why no field of `kind` can be filled; null if some can. */
export function whyNever(kind: FieldInfo["kind"]): string | null {
  return NEVER[kind] ?? null;
}

/** Why a field of `kind` that the library gives no choices cannot be filled; `xfa` if its form is one of XFA. */
export function whyEmpty(kind: FieldInfo["kind"], xfa: boolean): string {
  if (isButton(kind)) {
    return xfa ? "Filling an XFA form is not implemented yet" : "How it looks when on cannot be read";
  }
  return "It has no choices";
}
