<script lang="ts">
import { Field, FieldLabel } from "@ui-sdk/svelte/field";
import { SegmentedControl, SegmentedControlIndicator, SegmentedControlItem } from "@ui-sdk/svelte/segmented-control";
import { Slider, SliderControl, SliderIndicator, SliderThumb, SliderTrack, SliderValue } from "@ui-sdk/svelte/slider";
import type { Job } from "../../job.svelte.ts";
import ActionKey from "../../parts/ActionKey.svelte";
import InputPicker from "../../parts/InputPicker.svelte";
import NumberField from "../../parts/NumberField.svelte";
import RangeField from "../../parts/RangeField.svelte";
import { workspace } from "../../workspace.svelte.ts";
import { choose, type Settings, toImages } from "./render.ts";

const PRESETS = ["72", "150", "300"];
const MAX_DPI = 600;

let format: Settings["format"] = $state("Png");
let quality = $state(85);
let ranges = $state("");
let resolution: number | null = $state(150);
const input = $derived(workspace.current);
// Unknown while the file is locked; the action asks for its password.
const chosen = $derived(typeof input?.pages === "number" ? choose(ranges, input.pages) : null);

async function run(job: Job): Promise<void> {
  if (input && resolution !== null) {
    for (const { blob, name } of await toImages(job, input, { format, quality, ranges, resolution })) {
      workspace.addResult(name, blob);
    }
  }
}
</script>

<InputPicker />
<Field>
  <FieldLabel>Format</FieldLabel>
  <SegmentedControl
    value={format}
    onValueChange={(value) => {
      format = value === "Jpeg" ? "Jpeg" : "Png";
    }}
  >
    <SegmentedControlIndicator />
    <SegmentedControlItem value="Png">PNG</SegmentedControlItem>
    <SegmentedControlItem value="Jpeg">JPEG</SegmentedControlItem>
  </SegmentedControl>
</Field>
{#if format === "Jpeg"}
  <Field class="quality">
    <Slider min={1} bind:value={quality}>
      <FieldLabel>Quality</FieldLabel>
      <SliderValue />
      <SliderControl>
        <SliderTrack>
          <SliderIndicator />
          <SliderThumb />
        </SliderTrack>
      </SliderControl>
    </Slider>
  </Field>
{/if}
<div class="resolution">
  <NumberField
    label="Pixels per inch"
    less="Lower resolution"
    max={MAX_DPI}
    min={1}
    more="Higher resolution"
    bind:value={resolution}
  />
  <SegmentedControl
    aria-label="Common resolutions"
    value={PRESETS.find((preset) => Number(preset) === resolution) ?? null}
    onValueChange={(value) => {
      resolution = Number(value);
    }}
  >
    <SegmentedControlIndicator />
    {#each PRESETS as preset (preset)}
      <SegmentedControlItem value={preset}>{preset}</SegmentedControlItem>
    {/each}
  </SegmentedControl>
</div>
<RangeField
  description="Like 1-3, 7-9."
  problem={chosen?.error ?? undefined}
  label="Pages"
  placeholder="All"
  bind:value={ranges}
/>
<div class="actions">
  <ActionKey
    icon="to-images"
    label="Make images"
    primary
    disabled={resolution === null || (chosen !== null && !chosen.pages?.length)}
    task={run}
  />
</div>

<style>
.resolution {
  display: flex;
  flex-wrap: wrap;
  gap: 1rem;
  align-items: flex-end;

  /* As high as the keys' faces, above their walls. */
  & > :global([data-slot="segmented-control"]) {
    margin-bottom: 3px;
  }
}
</style>
