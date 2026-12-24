<script lang="ts">
import { ColorPicker, ColorPickerInput, ColorPickerSwatches, ColorPickerSwatchItem } from "@ui-sdk/svelte/color-picker";
import { Field, FieldError, FieldLabel } from "@ui-sdk/svelte/field";
import { Input } from "@ui-sdk/svelte/input";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@ui-sdk/svelte/select";
import { desk } from "../../desk/desk.svelte.ts";
import { type PageRef, sizeOf } from "../../desk/file.ts";
import { counted } from "../../desk/names.ts";
import Icon from "../../parts/Icon.svelte";
import LossNote from "../../parts/LossNote.svelte";
import NumberField from "../../parts/NumberField.svelte";
import { MM } from "../../parts/papers.ts";
import SliderField from "../../parts/SliderField.svelte";
import { noted } from "../../parts/text.ts";
import { wholeProblem } from "../../parts/whole.ts";
import type { PanelProps } from "../../tools.ts";
import PanelForm from "../PanelForm.svelte";
import { known } from "../stamp/checked.svelte.ts";
import PlaceField from "../stamp/PlaceField.svelte";
import Preview from "../stamp/Preview.svelte";
import { crowded, drawn, type Look, stamp } from "../stamp/stamp.ts";
import { FONTS, run, settings } from "./settings.svelte.ts";

const HUNDRED = 100;
/** In points. */
const [MARGIN, SMALLEST, LARGEST] = [10 * MM, 4, 1000];
/** Without its transparency, which has a field of its own. */
const HEX = "#rrggbb".length;
/** By code. */
const COLORS = Object.entries({
  "#000000": "Black",
  "#808080": "Grey",
  "#c62828": "Red",
  "#1565c0": "Blue",
  "#2e7d32": "Green",
  "#ef6c00": "Orange",
});

const { close }: PanelProps = $props();

const text = $derived(settings.text.trim());
const line = known(() => ({ font: settings.font, text }));
const problem = $derived.by(() => {
  const found = line();
  return found && "problem" in found ? found.problem : null;
});
const look: Look | null = $derived(
  settings.size === null || wholeProblem(settings.size, SMALLEST, LARGEST) !== undefined
    ? null
    : {
        color: settings.color,
        font: settings.font,
        margin: MARGIN,
        opacity: settings.opacity / HUNDRED,
        place: settings.place,
        size: settings.size,
      },
);
const textOf = $derived.by(() => {
  const [found, style, words] = [line(), look, text];
  if (words === "" || style === null || found === null || "problem" in found) {
    return null;
  }
  return (one: PageRef) => drawn(sizeOf(one), words, found.width, style);
});
const smaller = $derived.by(() => {
  const found = line();
  return text === "" || look === null || found === null || "problem" in found
    ? 0
    : crowded(desk.targetPages, found.width, look).length;
});
const blocked = $derived.by(() => {
  if (desk.targetPages.length === 0) {
    return "No pages to mark";
  }
  if (text === "") {
    return "Enter the text first";
  }
  if (problem !== null) {
    return "Correct the text first";
  }
  if (look === null) {
    return "Correct the size first";
  }
  return textOf === null ? "Checking the text" : null;
});
const [file, page] = $derived([desk.targets[0], desk.targetPages[0]]);

async function apply(): Promise<void> {
  const [draw, { targetPages, targets }] = [textOf, desk];
  if (draw === null) {
    return;
  }
  const pages = new Set(targetPages);
  await run.start(
    "Adding the watermark",
    async (job) => stamp(job, targets, (one) => (pages.has(one) ? draw(one) : null)),
    ({ failed, made }) => {
      if (made.size > 0) {
        const files = [...made.keys()];
        const marked = files.flatMap((one) => one.pages.filter((found) => pages.has(found))).length;
        desk.swap(
          new Map([...made].map(([one, other]) => [one, [other]])),
          noted(`Watermark added to ${counted(marked, "page")}`, files),
        );
        close();
      }
      return { failed };
    },
  );
}
</script>

<PanelForm action="Add watermark" {blocked} changes={desk.targets} onApply={apply} {run}>
  <Field invalid={problem !== null}>
    <FieldLabel>Text</FieldLabel>
    <Input autocomplete="off" bind:value={settings.text} />
    <FieldError>{problem}</FieldError>
  </Field>
  {#if file && page}
    <Preview {file} {page} {textOf} />
  {/if}
  <Field>
    <FieldLabel>Font</FieldLabel>
    <Select
      items={FONTS}
      value={settings.font}
      onValueChange={(font) => {
        settings.font = font ?? settings.font;
      }}
    >
      <SelectTrigger><SelectValue /><Icon name="chevron" /></SelectTrigger>
      <SelectContent>
        {#each FONTS as { label, value } (value)}
          <SelectItem {value}>{label}</SelectItem>
        {/each}
      </SelectContent>
    </Select>
  </Field>
  <NumberField label="Size (points)" max={LARGEST} min={SMALLEST} bind:value={settings.size} />
  <Field>
    <FieldLabel>Colour</FieldLabel>
    <ColorPicker
      format="hex"
      value={settings.color}
      onValueChange={(color) => {
        settings.color = color.slice(0, HEX);
      }}
    >
      <div class="colors">
        <ColorPickerSwatches aria-label="Colours">
          {#each COLORS as [color, name] (color)}
            <ColorPickerSwatchItem value={color} aria-label={name} />
          {/each}
        </ColorPickerSwatches>
        <ColorPickerInput aria-label="Colour code" />
      </div>
    </ColorPicker>
  </Field>
  <SliderField label="Opacity (%)" bind:value={settings.opacity} />
  <PlaceField rows={["top", "middle", "bottom"]} bind:value={settings.place} />
  {#snippet summary()}
    {#if smaller > 0}
      <p>Smaller on {counted(smaller, "page")}, to fit.</p>
    {/if}
    <LossNote files={desk.targets} />
  {/snippet}
</PanelForm>

<style>
.colors {
  display: grid;
  gap: 0.5rem;
}
</style>
