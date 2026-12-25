<script lang="ts">
import { FieldLegend, FieldSet } from "@ui-sdk/svelte/field";
import { Radio, RadioGroup, RadioIndicator } from "@ui-sdk/svelte/radio";
import type { Across, Down, Place } from "./stamp.ts";

interface Props {
  rows: readonly Down[];
  value: Place;
}

const ACROSS: readonly (readonly [across: Across, name: string])[] = [
  ["Start", "left"],
  ["Center", "centre"],
  ["End", "right"],
];
const DOWN: Readonly<Record<Down, string>> = { bottom: "Bottom", middle: "Middle", top: "Top" };

let { rows, value = $bindable() }: Props = $props();
const places = $derived(
  rows.flatMap((down) =>
    ACROSS.map(([across, side]) => ({
      key: `${down} ${across}`,
      name: `${DOWN[down]} ${side}`,
      place: { across, down },
    })),
  ),
);
</script>

<FieldSet>
  <FieldLegend>Place</FieldLegend>
  <RadioGroup
    aria-label="Place"
    class="places"
    value={`${value.down} ${value.across}`}
    onValueChange={(chosen) => {
      value = places.find(({ key }) => key === chosen)?.place ?? value;
    }}
  >
    {#each places as { key, name } (key)}
      <Radio aria-label={name} value={key}><RadioIndicator /></Radio>
    {/each}
  </RadioGroup>
</FieldSet>

<style>
/* As they are on a page. */
:global(.places[data-slot="radio-group"]) {
  display: grid;
  grid-template-columns: repeat(3, auto);
  gap: 1.25rem;
  justify-content: space-between;
  width: 9rem;
  padding: 0.75rem;
  border: 1px solid var(--seam);
}
</style>
