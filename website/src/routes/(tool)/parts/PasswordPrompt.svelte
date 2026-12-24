<script lang="ts">
import { Button } from "@ui-sdk/svelte/button";
import {
  Dialog,
  DialogBackdrop,
  DialogClose,
  DialogContent,
  type DialogContentState,
  DialogDescription,
  DialogTitle,
} from "@ui-sdk/svelte/dialog";
import { Field, FieldError, FieldLabel } from "@ui-sdk/svelte/field";
import { PasswordInput, PasswordInputControl, PasswordInputToggle } from "@ui-sdk/svelte/password-input";
import { desk } from "../desk/desk.svelte.ts";
import { type PasswordAnswer, type PasswordRequest, passwordDialog } from "../password.ts";
import Icon from "./Icon.svelte";

let password = $state("");
let wrong = $state(false);

/** Null if `given` is wrong. */
async function attempt({ check }: PasswordRequest, given: string): Promise<PasswordAnswer | null> {
  try {
    return (await check(given)) ? { password: given } : null;
  } catch (error) {
    return { error };
  }
}

async function submit(event: SubmitEvent): Promise<void> {
  event.preventDefault();
  const request = passwordDialog.getPayload();
  if (request === undefined) {
    return;
  }
  const answer = await attempt(request, password);
  // Cancelled meanwhile, the dialog may already ask about another file.
  if (passwordDialog.getPayload() !== request) {
    return;
  }
  if (answer === null) {
    wrong = true;
    desk.happened = { kind: "error" };
  } else {
    passwordDialog.close({ returnValue: answer });
  }
}
</script>

<Dialog
  controller={passwordDialog}
  onOpenChange={(opened) => {
    desk.asking = opened;
    // UI SDK's password input warns if it is removed while it has the focus.
    if (document.activeElement instanceof HTMLInputElement) {
      document.activeElement.blur();
    }
    password = "";
    wrong = false;
  }}
>
  <DialogBackdrop />
  <DialogContent>
    {#snippet children({ payload }: DialogContentState<PasswordRequest>)}
      <DialogTitle>Password needed</DialogTitle>
      <DialogDescription>{payload?.name} is encrypted.</DialogDescription>
      <form class="stack" onsubmit={submit}>
        <Field invalid={wrong}>
          <FieldLabel>Password</FieldLabel>
          <PasswordInput
            autoComplete="off"
            bind:value={password}
            onValueChange={() => {
              wrong = false;
            }}
          >
            <PasswordInputControl />
            <PasswordInputToggle aria-label="Show password"><Icon name="eye" /></PasswordInputToggle>
          </PasswordInput>
          <FieldError>Wrong password</FieldError>
        </Field>
        <div class="actions">
          <DialogClose>Cancel</DialogClose>
          <Button type="submit" data-variant="solid">Open</Button>
        </div>
      </form>
    {/snippet}
  </DialogContent>
</Dialog>
