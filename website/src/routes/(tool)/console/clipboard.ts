// Pasting: files from the system's clipboard, else the pages cut or copied here.
import { desk, type Place } from "../desk/desk.svelte.ts";
import { TYPES, takeIn, WRONG } from "../parts/aim.ts";

/** The place after the last page selected, else after the page focused last. */
function placeHere(): Place | undefined {
  const page = desk.chosen.at(-1)?.id ?? desk.at;
  const file = page === null ? undefined : desk.fileWith(page);
  if (!file || desk.whyShut(file) !== null) {
    return;
  }
  return { before: file.pages[file.pages.findIndex(({ id }) => id === page) + 1]?.id ?? null, file: file.id };
}

/** Pastes what `event` brings. Pages copied here replace what the clipboard had, so files in it are newer. */
export function paste(event: ClipboardEvent): void {
  const given = [...(event.clipboardData?.files ?? [])];
  const files = given.filter(({ type }) => TYPES.has(type));
  if (files.length > 0) {
    event.preventDefault();
    takeIn(files, placeHere());
  } else if (desk.canPaste) {
    event.preventDefault();
    desk.paste();
  } else if (given.length > 0) {
    desk.turnAway(
      given.map(({ name }) => name),
      `${WRONG}.`,
    );
  }
}
