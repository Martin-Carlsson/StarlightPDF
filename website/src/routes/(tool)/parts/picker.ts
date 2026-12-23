import { createFileInputController } from "@ui-sdk/svelte/file-input";

/** The file input of parts/FilePicker.svelte, opened by the one parts/AddFiles.svelte that shows. */
export const picker = createFileInputController();
