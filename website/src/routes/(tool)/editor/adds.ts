// Whether Apply only adds to a signed file. What it changes or deletes would stay readable in the file, before what is
// added, so that is never saved so.
import type { DeskFile } from "../desk/file.ts";
import { keepsOf } from "../desk/keeps.svelte.ts";
import { isAnnotation } from "./edits.ts";
import type { Session } from "./session.svelte.ts";

/** Whether all that `session` does to `file` leaves its signatures valid; false if that is not certain. */
export function onlyAdds(session: Session, file: DeskFile): boolean {
  const keeps = keepsOf(file);
  return (
    keeps !== "none" &&
    session.redactionsIn(file).length === 0 &&
    session.listed.every((edit) => edit.file !== file || isAnnotation(edit)) &&
    session.amended.every(
      (held) =>
        held.file !== file ||
        // Then one that the library gives as empty is (desk/form.ts).
        (keeps === "all" && "field" in held && typeof held.change === "string" && held.field.value === ""),
    )
  );
}
