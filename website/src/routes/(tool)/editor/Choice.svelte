<script lang="ts" generics="Value extends string">
import { Field, FieldLabel } from "@ui-sdk/svelte/field";
import { SegmentedControl, SegmentedControlIndicator, SegmentedControlItem } from "@ui-sdk/svelte/segmented-control";

// One of a few.
interface Props {
  /** Their names by their values. */
  items: Partial<Readonly<Record<Value, string>>>;
  label: string;
  onChoose: (value: Value) => void;
  value: Value;
}

const { items, label, onChoose, value }: Props = $props();
const choices = $derived(Object.entries(items) as [Value, string][]);
</script>

<Field>
  <FieldLabel>{label}</FieldLabel>
  <SegmentedControl {value} onValueChange={(next) => next !== null && onChoose(next as Value)}>
    <SegmentedControlIndicator />
    {#each choices as [one, text] (one)}
      <SegmentedControlItem value={one}>{text}</SegmentedControlItem>
    {/each}
  </SegmentedControl>
</Field>
