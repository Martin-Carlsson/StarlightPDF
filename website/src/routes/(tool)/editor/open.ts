import { createDialogController } from "@ui-sdk/svelte/dialog";
import { desk } from "../desk/desk.svelte.ts";
import { type DeskFile, pristine } from "../desk/file.ts";
import { stillThere } from "../desk/focus.ts";
import { isFillable } from "../desk/forms.svelte.ts";
import { FORM } from "../desk/source.ts";
import type { Edit } from "./edits.ts";
import { lostForm } from "./fields.ts";
import { type Mode, Session } from "./session.svelte.ts";

/** The dialog of editor/Editor.svelte. */
export const editor = createDialogController<Session>();

let opener: HTMLElement | undefined;

/** Whether `file` has a form with fields of a kind that can be filled, as far as is known without reading it. */
export function hasForm(file: DeskFile): boolean {
  const source = pristine(file);
  return source !== null && isFillable(source);
}

/** Why no form can be filled in what the keys act on; null if one may be: which fields can be, reading it tells. */
export function whyNoForm(): string | null {
  const { targets } = desk;
  if (targets.some(hasForm)) {
    return null;
  }
  // One whose pages have changed is rebuilt without it.
  if (targets.some(lostForm)) {
    return "Its pages have changed, so its form is lost";
  }
  if (targets.some((file) => pristine(file)?.loses.includes(FORM))) {
    return "Only fields that cannot be filled here yet";
  }
  return targets.length < desk.files.length ? "No form in what is selected or unlocked" : "No file has a form";
}

/** The `id` of the page to open on when none is given. */
function firstPage(mode: Mode): string | undefined {
  const form = mode === "forms" ? desk.targets.find(hasForm) : undefined;
  return (form?.pages[0] ?? desk.chosen[0] ?? desk.pages[0])?.id;
}

/**
 * Opens the editor on the page `id`, with the places `found` on it pointed out, in points from its top-left as it shows;
 * or on the first of what is selected or there, for "forms" on its first field. The row of the annotation `note`, by its
 * number on the page, gets the focus. Asks for the password of a locked file.
 */
export async function openEditor(
  mode: Mode,
  id?: string,
  found: readonly Edit["box"][] = [],
  note: number | null = null,
): Promise<void> {
  const from = document.activeElement;
  const page = id ?? firstPage(mode);
  const file = desk.files.find(({ pages }) => pages.some((one) => one.id === page));
  if (file && desk.whyShut(file) !== null) {
    await desk.reopen(file);
  }
  if (page !== undefined && desk.pages.some((one) => one.id === page)) {
    opener = from instanceof HTMLElement ? from : undefined;
    editor.open({ payload: new Session(page, mode, { found, note, seeks: mode === "forms" && id === undefined }) });
  }
}

/** Opens the editor to look at the page `id`. */
export async function lookAt(id: string): Promise<void> {
  await openEditor("hand", id);
}

/** What gets the focus once the editor closes: the page shown last, if it is another, else what had it, else what is near. */
export function afterEditor(): HTMLElement | null {
  const { page, start } = editor.getPayload() ?? {};
  const shown = page === undefined ? null : document.querySelector<HTMLElement>(`[data-page="${page}"]`);
  if (shown && (page !== start || !opener?.isConnected)) {
    shown.scrollIntoView({ behavior: "instant", block: "nearest", inline: "nearest" });
    return shown;
  }
  return stillThere(opener);
}
