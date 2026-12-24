<script lang="ts">
import { Field, FieldLabel } from "@ui-sdk/svelte/field";
import { Label } from "@ui-sdk/svelte/label";
import { SegmentedControl, SegmentedControlIndicator, SegmentedControlItem } from "@ui-sdk/svelte/segmented-control";
import { Switch, SwitchThumb } from "@ui-sdk/svelte/switch";
import { desk } from "../../desk/desk.svelte.ts";
import { counted } from "../../desk/names.ts";
import { baseName } from "../../library.ts";
import ResolutionField from "../../parts/ResolutionField.svelte";
import { problemOf } from "../../parts/resolution.ts";
import SliderField from "../../parts/SliderField.svelte";
import type { PanelProps } from "../../tools.ts";
import PanelForm from "../PanelForm.svelte";
import { toImages } from "./render.ts";
import { run, settings } from "./settings.svelte.ts";
import { isImage, isTooLarge, pixelsOf, sizesText, sizeText } from "./size.ts";

const { close: _ }: PanelProps = $props();

const pages = $derived(desk.targetPages);
const images = $derived(pages.filter(isImage).length);
const alone = $derived(images > 0 && images === pages.length);
const original = $derived(images > 0 && (settings.original ?? alone));
/** Null while the resolution is wrong and some page needs it. */
const scale = $derived.by(() => {
  if (problemOf(settings.resolution) !== undefined || settings.resolution === null) {
    return original && alone ? { original, resolution: 1 } : null;
  }
  return { original, resolution: settings.resolution };
});
const blocked = $derived.by(() => {
  if (pages.length === 0) {
    return "No pages to save";
  }
  if (scale === null) {
    return "Correct the resolution first";
  }
  const large = pages.find((page) => isTooLarge(pixelsOf(page, scale)));
  if (!large) {
    return null;
  }
  const file = desk.fileWith(large.id);
  const number = (file?.pages.indexOf(large) ?? 0) + 1;
  return `Page ${number} of ${file?.name} would be too large: ${sizeText(pixelsOf(large, scale))}. Lower the resolution.`;
});
const makes = $derived(
  `${counted(pages.length, "image")} from ${counted(desk.targets.length, "file")}${pages.length > 1 ? ", in a ZIP" : ""}`,
);

async function save(): Promise<void> {
  if (scale === null) {
    return;
  }
  const { targetPages, targets } = desk;
  const given = { ...scale, format: settings.format, quality: settings.quality };
  const [first] = targets;
  const archive = targets.length === 1 && first ? `${baseName(first.name)}-images.zip` : "images.zip";
  await run.start(
    "Making images",
    async (job) => toImages(job, targets, new Set(targetPages), given),
    async ({ failed, made }, job) => {
      await desk.save(made, job, archive);
      return { done: made.length > 0 ? [`${desk.note}.`] : [], failed };
    },
  );
}
</script>

<PanelForm action="Download images" {blocked} onApply={save} {run}>
  <Field>
    <FieldLabel>Format</FieldLabel>
    <SegmentedControl
      value={settings.format}
      onValueChange={(value) => {
        settings.format = value === "Jpeg" ? "Jpeg" : "Png";
      }}
    >
      <SegmentedControlIndicator />
      <SegmentedControlItem value="Png">PNG</SegmentedControlItem>
      <SegmentedControlItem value="Jpeg">JPEG</SegmentedControlItem>
    </SegmentedControl>
  </Field>
  {#if images > 0}
    <Label>
      <Switch
        checked={original}
        onCheckedChange={(on) => {
          settings.original = on;
        }}
        ><SwitchThumb /></Switch
      >
      Original image size
    </Label>
  {/if}
  {#if !(original && alone)}
    <ResolutionField bind:value={settings.resolution} />
  {/if}
  {#if settings.format === "Jpeg"}
    <SliderField label="Quality" bind:value={settings.quality} />
  {/if}
  {#if pages.length > 0}
    <output class="makes"> {makes}{scale ? `, ${sizesText(pages, scale)}` : ""} </output>
  {/if}
</PanelForm>
