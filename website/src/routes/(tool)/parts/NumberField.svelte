<script lang="ts">
import { Field, FieldError, FieldLabel } from "@ui-sdk/svelte/field";
import {
  NumberInput,
  NumberInputControl,
  NumberInputDecrement,
  NumberInputGroup,
  NumberInputIncrement,
} from "@ui-sdk/svelte/number-input";
import Icon from "./Icon.svelte";

interface Props {
  /** Shown, and the field is invalid, if given. */
  problem?: string | undefined;
  label: string;
  /** Names the key that lowers the value. */
  less?: string;
  max?: number;
  min: number;
  /** Names the key that raises the value. */
  more?: string;
  /** Null while empty. */
  value: number | null;
}

let { problem, label, less = "Decrease", max, min, more = "Increase", value = $bindable() }: Props = $props();
</script>

<Field invalid={problem !== undefined}>
  <FieldLabel>{label}</FieldLabel>
  <NumberInput {min} {...max === undefined ? {} : { max }} bind:value>
    <NumberInputGroup>
      <NumberInputDecrement aria-label={less}><Icon name="minus" /></NumberInputDecrement>
      <NumberInputControl />
      <NumberInputIncrement aria-label={more}><Icon name="add" /></NumberInputIncrement>
    </NumberInputGroup>
  </NumberInput>
  <FieldError>{problem}</FieldError>
</Field>
