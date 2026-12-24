import { createDialogController } from "@ui-sdk/svelte/dialog";
import { desk } from "../desk/desk.svelte.ts";
import { stillThere } from "../desk/focus.ts";
import { type Mode, Session } from "./session.svelte.ts";

/** The dialog of editor/Editor.svelte. */
export const editor = createDialogController<Session>();

let opener: HTMLElement | undefined;

/** Opens the editor on the page `id`, or on the first of what is selected or there; asks for the password of a locked file. */
export async function openEditor(mode: Mode, id = (desk.chosen[0] ?? desk.pages[0])?.id): Promise<void> {
  const from = document.activeElement;
  const file = id === undefined ? undefined : desk.files.find(({ pages }) => pages.some((page) => page.id === id));
  if (file && desk.whyShut(file) !== null) {
    await desk.reopen(file);
  }
  if (id !== undefined && desk.pages.some((page) => page.id === id)) {
    opener = from instanceof HTMLElement ? from : undefined;
    editor.open({ payload: new Session(id, mode) });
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
