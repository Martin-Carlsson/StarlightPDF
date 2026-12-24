// Whether Apply only adds to a signed file. What it changes or deletes would stay readable in the file, before what is
// added, so that is never saved so; nor is what is filled in, as a field that shows as empty may not be.
import { isAddable } from "../desk/addable.svelte.ts";
import type { DeskFile } from "../desk/file.ts";
import { isAnnotation } from "./edits.ts";
import type { Session } from "./session.svelte.ts";

/** Whether all that `session` does to `file` is to add notes, highlights and links, after what was signed. */
export function onlyAdds(session: Session, file: DeskFile): boolean {
  return (
    isAddable(file) &&
    session.redactionsIn(file).length === 0 &&
    session.listed.every((edit) => edit.file !== file || isAnnotation(edit)) &&
    session.amended.every((held) => held.file !== file)
  );
}
