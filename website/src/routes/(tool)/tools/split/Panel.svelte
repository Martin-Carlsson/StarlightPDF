<script lang="ts">
import { SegmentedControl, SegmentedControlIndicator, SegmentedControlItem } from "@ui-sdk/svelte/segmented-control";
import { desk } from "../../desk/desk.svelte.ts";
import { counted } from "../../desk/names.ts";
import NumberField from "../../parts/NumberField.svelte";
import RangeField from "../../parts/RangeField.svelte";
import { namesOf } from "../../parts/text.ts";
import type { PanelProps } from "../../tools.ts";
import PanelForm from "../PanelForm.svelte";
import { type Cut, FEWEST, leftOutOf, marksOf, planOf, split } from "./cut.ts";
import { settings } from "./settings.svelte.ts";

const MODES: readonly { readonly label: string; readonly value: Cut["mode"] }[] = [
  { label: "Every N", value: "every" },
  { label: "Into N", value: "into" },
  { label: "Ranges", value: "ranges" },
  { label: "Selected", value: "selected" },
];

const { close }: PanelProps = $props();

const picked = $derived(desk.chosen.length > 0);
const modes = $derived(MODES.filter(({ value }) => value !== "selected" || picked));
/** Without a selection there is none to cut at. */
const mode = $derived(settings.mode === "selected" && !picked ? "every" : settings.mode);
const plan = $derived(planOf({ ...settings, before: desk.selection, mode }, desk.targets));
const empty = $derived(mode === "ranges" && settings.ranges.trim() === "");
const made = $derived([...plan.cuts.values()].reduce((sum, parts) => sum + parts.length, 0));
const makes = $derived(`Makes ${counted(made, "file")}${desk.targets.length > 1 ? ` from ${plan.cuts.size}` : ""}.`);
const leftOut = $derived(leftOutOf(plan));
const blocked = $derived.by(() => {
  if (desk.targets.length === 0) {
    return "No files to split";
  }
  if (empty) {
    return "Enter the pages of each file";
  }
  if (plan.problem !== null) {
    // The field says it, unless it is about the pages there are.
    return mode === "into" ? plan.problem : `Correct the ${mode === "ranges" ? "ranges" : "number"} first`;
  }
  return made === 0 ? "Nothing to cut" : null;
});

$effect(() => {
  desk.marks = marksOf(plan);
  desk.leftOut = leftOut;
  return () => {
    desk.marks = new Map();
    desk.leftOut = new Set();
  };
});

function apply(): void {
  desk.swap(split(plan), `Split into ${counted(made, "file")}`);
  close();
}
</script>

<PanelForm action="Split now" {blocked} changes={[...plan.cuts.keys()]} onApply={apply}>
  <SegmentedControl
    aria-label="How to split"
    value={mode}
    onValueChange={(chosen) => {
      settings.mode = MODES.find(({ value }) => value === chosen)?.value ?? "every";
    }}
  >
    <SegmentedControlIndicator />
    {#each modes as { label, value } (value)}
      <SegmentedControlItem {value}>{label}</SegmentedControlItem>
    {/each}
  </SegmentedControl>
  {#if mode === "every"}
    <NumberField label="Pages per file" less="Fewer pages" min={1} more="More pages" bind:value={settings.every} />
  {:else if mode === "into"}
    <NumberField label="Number of files" less="Fewer files" min={FEWEST} more="More files" bind:value={settings.into} />
  {:else if mode === "ranges"}
    <RangeField
      description="One file per range, like 1-3, 7-9."
      problem={empty ? undefined : (plan.problem ?? undefined)}
      label="Page ranges"
      bind:value={settings.ranges}
    />
  {:else}
    <p>Cuts before each selected page.</p>
  {/if}
  {#if made + plan.misfits.length + plan.whole.length > 0}
    <output class="makes">
      {#if made > 0}
        <p>{makes}</p>
      {/if}
      {#if leftOut.size > 0}
        <p>Leaves out {counted(leftOut.size, "page")}.</p>
      {/if}
      {#if plan.misfits.length > 0}
        <p>Too few pages, so left alone: {namesOf(plan.misfits)}.</p>
      {/if}
      {#if plan.whole.length > 0}
        <p>Stays in one piece: {namesOf(plan.whole)}.</p>
      {/if}
    </output>
  {/if}
</PanelForm>

<style>
.makes {
  display: grid;
  gap: 0.25rem;
  overflow-wrap: anywhere;
}
</style>
