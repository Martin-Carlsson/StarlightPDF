<script lang="ts">
import { Checkbox, CheckboxGroup, CheckboxIndicator } from "@ui-sdk/svelte/checkbox";
import { Field, FieldLabel } from "@ui-sdk/svelte/field";
import { Label } from "@ui-sdk/svelte/label";
import { Slider, SliderControl, SliderIndicator, SliderThumb, SliderTrack, SliderValue } from "@ui-sdk/svelte/slider";
import { Switch, SwitchThumb } from "@ui-sdk/svelte/switch";
import type { Optimization } from "starlightpdf";
import type { Job } from "../../job.svelte.ts";
import { baseName, openInput, saveDocument } from "../../library.ts";
import ActionKey from "../../parts/ActionKey.svelte";
import Icon from "../../parts/Icon.svelte";
import InputPages from "../../parts/InputPages.svelte";
import NumberField from "../../parts/NumberField.svelte";
import { workspace } from "../../workspace.svelte.ts";

const OPTIMIZATIONS: readonly { readonly label: string; readonly value: Optimization }[] = [
  { label: "Subset fonts", value: "SubsetFonts" },
  { label: "Merge duplicates", value: "Deduplicate" },
  { label: "Compress streams", value: "CompressStreams" },
  { label: "Pack objects into streams", value: "ObjectStreams" },
];

const MAX_RESOLUTION = 2400;

let quality = $state(75);
let downsample = $state(false);
let resolution: number | null = $state(150);
let grayscale = $state(false);
let chosen: string[] = $state.raw(OPTIMIZATIONS.map(({ value }) => value));

async function compress(job: Job): Promise<void> {
  const input = workspace.current;
  if (input === undefined) {
    return;
  }
  const options = {
    imageQuality: quality,
    optimizations: OPTIMIZATIONS.map(({ value }) => value).filter((value) => chosen.includes(value)),
    ...(downsample && resolution !== null && { imageResolution: resolution }),
    ...(grayscale && { colorSpace: "Gray" as const }),
  };
  const pdf = await openInput(input);
  try {
    const blob = await saveDocument(job, pdf, options);
    workspace.addResult(`${baseName(input.name)}-compressed.pdf`, blob, {
      before: input.file.size,
      password: input.password,
    });
  } finally {
    await pdf.close();
  }
}
</script>

<InputPages />
<div class="stack settings">
  <Field>
    <Slider bind:value={quality} min={1} max={100}>
      <div class="actions">
        <FieldLabel>Image quality</FieldLabel>
        <SliderValue />
      </div>
      <SliderControl>
        <SliderTrack>
          <SliderIndicator />
          <SliderThumb />
        </SliderTrack>
      </SliderControl>
    </Slider>
  </Field>
  <Label>
    <Switch bind:checked={downsample}><SwitchThumb /></Switch>
    Downsample images
  </Label>
  {#if downsample}
    <NumberField label="Resolution (DPI)" max={MAX_RESOLUTION} min={1} bind:value={resolution} />
  {/if}
  <Label>
    <Switch bind:checked={grayscale}><SwitchThumb /></Switch>
    Grayscale
  </Label>
  <CheckboxGroup class="stack" aria-label="Optimizations" bind:value={chosen}>
    {#each OPTIMIZATIONS as { label, value } (value)}
      <Label>
        <Checkbox {value}>
          <CheckboxIndicator><Icon name="check" /></CheckboxIndicator>
        </Checkbox>
        {label}
      </Label>
    {/each}
  </CheckboxGroup>
</div>
<ActionKey icon="compress" label="Compress" primary disabled={downsample && resolution === null} task={compress} />

<style>
.settings {
  width: min(100%, 24rem);
}
</style>
