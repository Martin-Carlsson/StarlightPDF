<script lang="ts">
import { Field, FieldError, FieldLabel } from "@ui-sdk/svelte/field";
import { PasswordInput, PasswordInputControl, PasswordInputToggle } from "@ui-sdk/svelte/password-input";
import Icon from "../../parts/Icon.svelte";
import { steady } from "../../parts/steady.svelte.ts";
import { refusalOf, type Strength } from "./protect.ts";

interface Props {
  cipher: Strength;
  label: string;
  /** Why `cipher` does not take `value`; null if it does. */
  problem: string | null;
  /** Whether it has the key that shows and hides what is typed. */
  toggle?: boolean;
  value: string;
  visible: boolean;
}

let {
  cipher,
  label,
  problem = $bindable(),
  toggle = false,
  value = $bindable(),
  visible = $bindable(),
}: Props = $props();

const invalid = steady(() => problem !== null);

$effect(() => {
  let current = true;
  refusalOf(cipher, value)
    // Without the library nothing can be protected, which the key says.
    .catch(() => null)
    .then((why) => {
      if (current) {
        problem = why;
      }
    })
    .catch(reportError);
  return () => {
    current = false;
  };
});
</script>

<Field invalid={invalid()}>
  <FieldLabel>{label}</FieldLabel>
  <PasswordInput autoComplete="off" bind:value bind:visible>
    <PasswordInputControl />
    {#if toggle}
      <PasswordInputToggle aria-label="Show passwords"><Icon name="eye" /></PasswordInputToggle>
    {/if}
  </PasswordInput>
  <FieldError>{problem}</FieldError>
</Field>
