<script lang="ts">
import { Field, FieldDescription, FieldError, FieldLabel } from "@ui-sdk/svelte/field";
import { Input } from "@ui-sdk/svelte/input";
import { steady } from "./steady.svelte.ts";

interface Props {
  description: string;
  /** Shown, and the field is invalid, if given. */
  problem?: string | undefined;
  label: string;
  placeholder?: string;
  /** Text for `parseRanges` of ranges.ts. */
  value: string;
}

let { description, problem, label, placeholder, value = $bindable() }: Props = $props();
const invalid = steady(() => problem !== undefined);
</script>

<Field invalid={invalid()}>
  <FieldLabel>{label}</FieldLabel>
  <Input autocomplete="off" {placeholder} bind:value />
  <FieldDescription>{description}</FieldDescription>
  <FieldError>{problem}</FieldError>
</Field>
