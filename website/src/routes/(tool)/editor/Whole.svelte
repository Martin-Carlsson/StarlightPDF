<script lang="ts">
import NumberField from "../parts/NumberField.svelte";
import { steady } from "../parts/steady.svelte.ts";
import { wholeProblem } from "../parts/whole.ts";

// A whole number that is passed on once it is one within its bounds; until then it stays as typed.
interface Props {
  label: string;
  max: number;
  min: number;
  onChange: (value: number) => void;
  /** Shows while there is no value. */
  placeholder?: string | undefined;
  /** Any that it is already; null for none. */
  value: number | null;
}

const { label, max, min, onChange, placeholder, value }: Props = $props();
/** What was typed last, and the value then. */
let typed = $state.raw<{ readonly text: number | null; readonly was: number | null } | null>(null);
const now = steady(() => value);
</script>

<NumberField
  {label}
  {max}
  {min}
  now={now()}
  {placeholder}
  bind:value={
    () => (typed?.was === now() ? typed.text : now()),
    (next) => {
      if (next === null || wholeProblem(next, min, max) !== undefined) {
        typed = { text: next, was: now() };
      } else {
        typed = null;
        onChange(next);
      }
    }
  }
/>
