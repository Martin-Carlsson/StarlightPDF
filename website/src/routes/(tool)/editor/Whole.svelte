<script lang="ts">
import NumberField from "../parts/NumberField.svelte";
import { wholeProblem } from "../parts/whole.ts";

// A whole number that is passed on once it is one within its bounds; until then it stays as typed.
interface Props {
  label: string;
  max: number;
  min: number;
  onChange: (value: number) => void;
  value: number;
}

const { label, max, min, onChange, value }: Props = $props();
/** What was typed last, and the value then. */
let typed = $state.raw<{ readonly text: number | null; readonly was: number } | null>(null);
</script>

<NumberField
  {label}
  {max}
  {min}
  bind:value={
    () => (typed?.was === value ? typed.text : value),
    (next) => {
  if (next === null || wholeProblem(next, min, max) !== undefined) {
    typed = { text: next, was: value };
  } else {
    typed = null;
    onChange(next);
  }
}
  }
/>
