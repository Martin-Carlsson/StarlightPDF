<script lang="ts">
import { Field, FieldLabel } from "@ui-sdk/svelte/field";
import { SegmentedControl, SegmentedControlIndicator, SegmentedControlItem } from "@ui-sdk/svelte/segmented-control";
import type { PaperName } from "./papers.ts";

const PAPERS: readonly { readonly label: string; readonly value: PaperName }[] = [
  { label: "A4", value: "a4" },
  { label: "Letter", value: "letter" },
  { label: "A3", value: "a3" },
];

let { value = $bindable() }: { value: PaperName } = $props();
</script>

<Field>
  <FieldLabel>Paper</FieldLabel>
  <SegmentedControl
    {value}
    onValueChange={(chosen) => {
      value = PAPERS.find((paper) => paper.value === chosen)?.value ?? value;
    }}
  >
    <SegmentedControlIndicator />
    {#each PAPERS as { label, value: paper } (paper)}
      <SegmentedControlItem value={paper}>{label}</SegmentedControlItem>
    {/each}
  </SegmentedControl>
</Field>
