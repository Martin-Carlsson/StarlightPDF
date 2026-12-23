<script lang="ts">
import { Field, FieldError, FieldLabel } from "@ui-sdk/svelte/field";
import { PasswordInput, PasswordInputControl, PasswordInputToggle } from "@ui-sdk/svelte/password-input";
import { tick } from "svelte";
import type { PdfInput } from "../../inputs.svelte.ts";
import { Cancelled, type Job } from "../../job.svelte.ts";
import { baseName } from "../../library.ts";
import ActionKey from "../../parts/ActionKey.svelte";
import Icon from "../../parts/Icon.svelte";
import { workspace } from "../../workspace.svelte.ts";
import { decrypt, tryPassword } from "./unlock.ts";

interface Props {
  input: PdfInput;
}

const LABEL = "Remove password";

const { input }: Props = $props();
let password = $state("");
let refused = $state(false);
let note: HTMLElement | undefined = $state();

async function unlock(job: Job): Promise<void> {
  const file = input;
  if (file.locked && !(await tryPassword(file, password))) {
    refused = true;
    throw new Cancelled();
  }
  workspace.addResult(`${baseName(file.name)}-unlocked.pdf`, await decrypt(job, file));
  password = "";
  await tick();
  // The password input is gone, and the focus with it.
  if (document.activeElement === document.body) {
    note?.focus();
  }
}
</script>

{#if input.locked}
  <form
    onsubmit={(event) => {
      event.preventDefault();
      workspace.run(LABEL, unlock);
    }}
  >
    <Field invalid={refused}>
      <FieldLabel>Password</FieldLabel>
      <PasswordInput
        autoComplete="off"
        bind:value={password}
        onValueChange={() => {
          refused = false;
        }}
      >
        <PasswordInputControl />
        <PasswordInputToggle aria-label="Show password"><Icon name="eye" /></PasswordInputToggle>
      </PasswordInput>
      <FieldError>Wrong password</FieldError>
    </Field>
  </form>
{:else}
  <p bind:this={note} tabindex="-1">
    {input.encrypted
      ? "Encrypted, and open. The copy needs no password and restricts nothing."
      : "Not encrypted: there is no password to remove."}
  </p>
{/if}
<ActionKey
  icon="unlock"
  label={LABEL}
  primary
  disabled={input.locked ? password === "" : !input.encrypted}
  task={unlock}
/>
