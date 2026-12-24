<script lang="ts">
import { Checkbox, CheckboxIndicator } from "@ui-sdk/svelte/checkbox";
import { Field, FieldDescription, FieldError, FieldLabel } from "@ui-sdk/svelte/field";
import { Input } from "@ui-sdk/svelte/input";
import { Label } from "@ui-sdk/svelte/label";
import { SegmentedControl, SegmentedControlIndicator, SegmentedControlItem } from "@ui-sdk/svelte/segmented-control";
import { desk } from "../../desk/desk.svelte.ts";
import { type PageRef, sizeOf } from "../../desk/file.ts";
import { counted } from "../../desk/names.ts";
import Icon from "../../parts/Icon.svelte";
import LossNote from "../../parts/LossNote.svelte";
import NumberField from "../../parts/NumberField.svelte";
import { MM } from "../../parts/papers.ts";
import { steady } from "../../parts/steady.svelte.ts";
import { noted } from "../../parts/text.ts";
import { wholeProblem } from "../../parts/whole.ts";
import type { PanelProps } from "../../tools.ts";
import PanelForm from "../PanelForm.svelte";
import { known } from "../stamp/checked.svelte.ts";
import PlaceField from "../stamp/PlaceField.svelte";
import Preview from "../stamp/Preview.svelte";
import { crowded, drawn, type Look, stamp } from "../stamp/stamp.ts";
import { hasNumber, textsOf, widestOf } from "./numbers.ts";
import { FORMATS, run, settings } from "./settings.svelte.ts";

const CUSTOM = "custom";
const FONT = "Helvetica";
/** In points. */
const [SMALLEST, LARGEST] = [4, 144];
/** In millimetres. */
const WIDEST = 100;
const LAST_START = 1_000_000;

const { close }: PanelProps = $props();

const format = $derived((settings.format ?? settings.custom).trim());
const numbered = $derived(hasNumber(format));
const start = $derived(wholeProblem(settings.start, 0, LAST_START) === undefined ? settings.start : null);
const look: Look | null = $derived(
  settings.size === null ||
    settings.margin === null ||
    wholeProblem(settings.size, SMALLEST, LARGEST) !== undefined ||
    wholeProblem(settings.margin, 0, WIDEST) !== undefined
    ? null
    : { font: FONT, margin: settings.margin * MM, place: settings.place, size: settings.size },
);
const texts = $derived(
  start === null || !numbered
    ? new Map<PageRef, string>()
    : textsOf(desk.targets, new Set(desk.targetPages), { format, skip: settings.skip, start }),
);
const line = known(() => ({ font: FONT, text: texts.size > 0 ? widestOf(texts.values()) : format }));
const problem = $derived.by(() => {
  if (!numbered) {
    return "Put {n} where the number goes";
  }
  const found = line();
  return found && "problem" in found ? found.problem : null;
});
const invalid = steady(() => problem !== null);
const textOf = $derived.by(() => {
  const [found, style, all] = [line(), look, texts];
  if (style === null || found === null || "problem" in found) {
    return null;
  }
  return (page: PageRef) => {
    const text = all.get(page);
    return text === undefined ? null : drawn(sizeOf(page), text, found.width, style);
  };
});
const smaller = $derived.by(() => {
  const found = line();
  return look === null || found === null || "problem" in found
    ? 0
    : crowded([...texts.keys()], found.width, look).length;
});
const files = $derived(desk.targets.filter(({ pages }) => pages.some((page) => texts.has(page))));
const makes = $derived.by(() => {
  const [first] = texts.values();
  const last = [...texts.values()].at(-1);
  if (first === undefined) {
    return null;
  }
  if (files.length > 1) {
    return `${counted(texts.size, "page")} in ${counted(files.length, "file")}, each starting over.`;
  }
  return texts.size === 1 ? `1 page: “${first}”.` : `${texts.size} pages: “${first}” to “${last}”.`;
});
const blocked = $derived.by(() => {
  if (desk.targetPages.length === 0) {
    return "No pages to number";
  }
  if (problem !== null) {
    return "Correct the format first";
  }
  if (start === null || look === null) {
    return "Correct the numbers first";
  }
  if (texts.size === 0) {
    return "Page 1 is skipped, and there is no other";
  }
  return textOf === null ? "Checking the format" : null;
});
/** The first page that gets a number. */
const shown = $derived.by(() => {
  const [page] = texts.keys();
  const [file] = files;
  return file && page ? { file, page } : null;
});

async function apply(): Promise<void> {
  const [draw, targets] = [textOf, files];
  if (draw === null) {
    return;
  }
  const numbers = texts;
  await run.start(
    "Adding page numbers",
    async (job) => stamp(job, targets, draw),
    ({ failed, made }) => {
      if (made.size > 0) {
        const done = [...made.keys()];
        const pages = done.flatMap((file) => file.pages.filter((page) => numbers.has(page))).length;
        desk.swap(
          new Map([...made].map(([file, one]) => [file, [one]])),
          noted(`Numbers added to ${counted(pages, "page")}`, done),
        );
        close();
      }
      return { failed };
    },
  );
}
</script>

<PanelForm action="Add numbers" {blocked} changes={files} onApply={apply} {run}>
  <SegmentedControl
    aria-label="Format"
    value={settings.format ?? CUSTOM}
    onValueChange={(chosen) => {
      settings.format = FORMATS.find(({ value }) => value === chosen)?.value ?? null;
    }}
  >
    <SegmentedControlIndicator />
    {#each FORMATS as { label, value } (value)}
      <SegmentedControlItem {value}>{label}</SegmentedControlItem>
    {/each}
    <SegmentedControlItem value={CUSTOM}>Custom</SegmentedControlItem>
  </SegmentedControl>
  {#if settings.format === null}
    <Field invalid={invalid()}>
      <FieldLabel>Custom format</FieldLabel>
      <Input autocomplete="off" bind:value={settings.custom} />
      <FieldDescription>{"{n}"} is the number, {"{total}"} the last one.</FieldDescription>
      <FieldError>{problem}</FieldError>
    </Field>
  {/if}
  {#if shown}
    <Preview file={shown.file} page={shown.page} {textOf} />
  {/if}
  <PlaceField rows={["top", "bottom"]} bind:value={settings.place} />
  <NumberField label="Start at" max={LAST_START} min={0} bind:value={settings.start} />
  <Label>
    <Checkbox bind:checked={settings.skip}>
      <CheckboxIndicator><Icon name="check" /></CheckboxIndicator>
    </Checkbox>
    Skip page 1 of each file
  </Label>
  <NumberField label="Margin (mm)" max={WIDEST} min={0} bind:value={settings.margin} />
  <NumberField label="Size (points)" max={LARGEST} min={SMALLEST} bind:value={settings.size} />
  {#snippet summary()}
    {#if makes}
      <output class="makes">{makes}</output>
    {/if}
    {#if smaller > 0}
      <p>Smaller or nearer to the edge on {counted(smaller, "page")}, to fit.</p>
    {/if}
    <LossNote {files} />
  {/snippet}
</PanelForm>

<style>
.makes {
  overflow-wrap: anywhere;
}
</style>
