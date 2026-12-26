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
import { steady } from "./steady.svelte.ts";
import { keepTyped, wholeProblem } from "./whole.ts";

// A whole number. One that is not, or is out of bounds, stays as it was typed, and the field says what is wrong.
interface Props {
  label: string;
  /** Names the key that lowers the value. */
  less?: string;
  max?: number;
  min: number;
  /** Names the key that raises the value. */
  more?: string;
  /** One that it may have though it is not such a number. */
  now?: number | null;
  /** Null while empty; maybe one that `wholeProblem` refuses. */
  value: number | null;
}

let { label, less = "Decrease", max, min, more = "Increase", now, value = $bindable() }: Props = $props();
const problem = $derived(value === now ? undefined : wholeProblem(value, min, max));
const invalid = steady(() => problem !== undefined);
</script>

<Field invalid={invalid()}>
  <FieldLabel>{label}</FieldLabel>
  <!-- Without bounds, which it would silently enforce. -->
  <NumberInput bind:value onValueChange={keepTyped}>
    <NumberInputGroup>
      <NumberInputDecrement aria-label={less} disabled={value !== null && value <= min}>
        <Icon name="minus" />
      </NumberInputDecrement>
      <NumberInputControl />
      <NumberInputIncrement aria-label={more} disabled={max !== undefined && value !== null && value >= max}>
        <Icon name="add" />
      </NumberInputIncrement>
    </NumberInputGroup>
  </NumberInput>
  <FieldError>{problem}</FieldError>
</Field>
