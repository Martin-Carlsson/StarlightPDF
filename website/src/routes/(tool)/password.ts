import { createDialogController } from "@ui-sdk/svelte/dialog";

export interface PasswordRequest {
  /** Whether the password opens the file. */
  readonly check: (password: string) => Promise<boolean>;
  readonly name: string;
}

/** The password that opens the file, or what `check` threw. */
export type PasswordAnswer = { readonly error: unknown } | { readonly password: string };

/** The dialog of parts/PasswordPrompt.svelte. */
export const passwordDialog = createDialogController<PasswordRequest, PasswordAnswer>();

let last: Promise<unknown> = Promise.resolve();

/** The password the user gives for the file, or undefined if they give none; one file at a time. Throws what `check` throws. */
export async function askPassword(request: PasswordRequest): Promise<string | undefined> {
  const asked = last.then(async () => passwordDialog.open({ payload: request }));
  last = asked.catch(() => undefined);
  const { returnValue } = await asked;
  if (returnValue === undefined) {
    return;
  }
  if ("error" in returnValue) {
    throw returnValue.error;
  }
  return returnValue.password;
}
