<script lang="ts">
import { SegmentedControl, SegmentedControlIndicator, SegmentedControlItem } from "@ui-sdk/svelte/segmented-control";
import type { Job } from "../../job.svelte.ts";
import { baseName } from "../../library.ts";
import ActionKey from "../../parts/ActionKey.svelte";
import InputPages from "../../parts/InputPages.svelte";
import NumberField from "../../parts/NumberField.svelte";
import RangeField from "../../parts/RangeField.svelte";
import { workspace } from "../../workspace.svelte.ts";
import { type Cut, partsOf, split, startsOf } from "./cut.ts";

let every: number | null = $state(1);
let mode = $state<Cut["mode"]>("every");
let ranges = $state("");
const cut = $derived({ every, mode, ranges });
const input = $derived(workspace.current);
// Unknown while the file is locked; splitting asks for its password.
const planned = $derived(typeof input?.pages === "number" ? partsOf(cut, input.pages) : null);
const parts = $derived(planned?.parts ?? undefined);
const problem = $derived(mode === "ranges" && ranges.trim() === "" ? undefined : (planned?.error ?? undefined));

async function run(job: Job): Promise<void> {
  if (input) {
    const { name } = input;
    for (const [index, blob] of (await split(job, input, cut)).entries()) {
      workspace.addResult(`${baseName(name)}-${index + 1}.pdf`, blob);
    }
  }
}
</script>

<InputPages picked={parts && new Set(parts.flat())} starts={startsOf(parts ?? [])} />
<SegmentedControl
  aria-label="Cut"
  value={mode}
  onValueChange={(chosen) => {
    mode = chosen === "ranges" ? "ranges" : "every";
  }}
>
  <SegmentedControlIndicator />
  <SegmentedControlItem value="every">Every N pages</SegmentedControlItem>
  <SegmentedControlItem value="ranges">Ranges</SegmentedControlItem>
</SegmentedControl>
{#if mode === "every"}
  <NumberField {problem} label="Pages per file" less="Fewer pages" min={1} more="More pages" bind:value={every} />
{:else}
  <RangeField description="One file per range, like 1-3, 7-9." {problem} label="Page ranges" bind:value={ranges} />
{/if}
<div class="actions">
  <ActionKey icon="split" label="Split" primary disabled={planned !== null && !parts?.length} task={run} />
  {#if parts}
    <p class="hint">Makes {parts.length} {parts.length === 1 ? "file" : "files"}.</p>
  {/if}
</div>
