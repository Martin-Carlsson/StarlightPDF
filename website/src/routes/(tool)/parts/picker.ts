import { createFileInputController } from "@ui-sdk/svelte/file-input";
import type { Place } from "../desk/desk.svelte.ts";

/** The file input of parts/FilePicker.svelte. */
export const picker = createFileInputController();

let asked: Place | undefined;

/** Lets the user pick files, for new trays or, with `place`, for pages there. */
export function pickFiles(place?: Place): void {
  asked = place;
  picker.open();
}

/** The place that files were picked for. */
export function placeAsked(): Place | undefined {
  return asked;
}
