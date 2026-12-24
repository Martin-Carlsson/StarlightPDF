<script lang="ts">
import { Field, FieldLabel } from "@ui-sdk/svelte/field";
import { SegmentedControl, SegmentedControlIndicator, SegmentedControlItem } from "@ui-sdk/svelte/segmented-control";
import { onMount } from "svelte";
import { desk } from "../../desk/desk.svelte.ts";
import { partOf, sizeOf } from "../../desk/file.ts";
import { counted } from "../../desk/names.ts";
import NumberField from "../../parts/NumberField.svelte";
import PaperField from "../../parts/PaperField.svelte";
import { namesOf, without } from "../../parts/text.ts";
import type { PanelProps } from "../../tools.ts";
import { reader } from "../inside.svelte.ts";
import PanelForm from "../PanelForm.svelte";
import { layoutOf, MOST, PRESETS, problemOf, type Settings, sheetsOf, WIDEST } from "./grid.ts";
import { impose, type Part } from "./impose.ts";
import { leftOutOf, lossesIn } from "./losses.ts";
import { sheeted } from "./scope.ts";
import { run, settings } from "./settings.svelte.ts";

const LISTED = 3;
const ORIENTATIONS: readonly { readonly label: string; readonly value: Settings["orientation"] }[] = [
  { label: "Automatic", value: "auto" },
  { label: "Portrait", value: "portrait" },
  { label: "Landscape", value: "landscape" },
];

const { close }: PanelProps = $props();

/** Of each file, the pages that go on sheets: those selected, or all. */
const taken = $derived.by(() => {
  const pages = new Set(desk.targetPages);
  return sheeted().map((file) => {
    const chosen = file.pages.filter((page) => pages.has(page));
    const part = chosen.length === file.pages.length ? file : partOf(file, chosen);
    return { file, pages: part, ...leftOutOf(part) };
  });
});
const problem = $derived(problemOf(settings));
const parts: readonly Part[] = $derived(
  problem === null
    ? taken.flatMap(({ file, lost: names, pages }) => {
        const layout = layoutOf(settings, pages.pages.map(sizeOf));
        return layout ? [{ file, layout, lost: names, pages }] : [];
      })
    : [],
);
const unread = $derived(taken.flatMap((part) => part.unread));
const unprotected = $derived(lossesIn(taken, true));
const lost = $derived(lossesIn(taken, false));
/** The files with a loss that is not listed. */
const more = $derived(lost.slice(LISTED).reduce((sum, { files }) => sum + files.length, 0));
const made = $derived(parts.reduce((sum, { layout, pages }) => sum + sheetsOf(layout, pages.pages.length), 0));
/** How the sheets are, if all are the same. */
const looks = $derived.by(() => {
  const found = new Set(
    parts.map(
      ({ layout: { columns, rows, sheet } }) =>
        `${sheet.width > sheet.height ? "landscape" : "portrait"}, ${columns} across and ${rows} down`,
    ),
  );
  return found.size === 1 ? `, ${[...found].join("")}` : "";
});
const blocked = $derived.by(() => {
  if (taken.length === 0) {
    return "No pages to put on sheets";
  }
  if (problem !== null) {
    return problem;
  }
  if (parts.length < taken.length) {
    return "The margin leaves no room for the pages";
  }
  const damaged = taken.find(({ why }) => why !== null);
  if (damaged) {
    return `Cannot read ${damaged.file.name}. ${damaged.why}`;
  }
  return unread.length > 0 ? "Looking for what the sheets cannot keep" : null;
});

onMount(() => reader.reset());

$effect(() => {
  for (const source of unread) {
    reader.read(source).catch(reportError);
  }
});

async function apply(): Promise<void> {
  const given = parts;
  await run.start(
    "Making sheets",
    async (job) => impose(job, given),
    ({ failed, made: files }) => {
      if (files.size > 0) {
        const sheets = [...files.values()].reduce((sum, { pages }) => sum + pages.length, 0);
        const [first] = files.values();
        desk.swap(
          new Map([...files].map(([file, one]) => [file, [file, one]])),
          without(
            `${counted(sheets, "sheet")} made in ${files.size === 1 ? first?.name : counted(files.size, "new file")}`,
            given.flatMap((part) => (files.has(part.file) ? part.lost : [])),
          ),
        );
        close();
      }
      return { failed };
    },
  );
}
</script>

<PanelForm action="Make sheets" {blocked} onApply={apply} {run}>
  <Field>
    <FieldLabel>On each sheet</FieldLabel>
    <SegmentedControl
      value={String(settings.preset ?? "custom")}
      onValueChange={(chosen) => {
        settings.preset = PRESETS.find((preset) => String(preset) === chosen) ?? null;
      }}
    >
      <SegmentedControlIndicator />
      {#each PRESETS as preset (preset)}
        <SegmentedControlItem value={String(preset)}>{preset}</SegmentedControlItem>
      {/each}
      <SegmentedControlItem value="custom">Custom</SegmentedControlItem>
    </SegmentedControl>
  </Field>
  {#if settings.preset === null}
    <div class="grid">
      <NumberField
        label="Columns"
        less="Fewer columns"
        max={MOST}
        min={1}
        more="More columns"
        bind:value={settings.columns}
      />
      <NumberField label="Rows" less="Fewer rows" max={MOST} min={1} more="More rows" bind:value={settings.rows} />
    </div>
  {/if}
  <PaperField bind:value={settings.paper} />
  <Field>
    <FieldLabel>Orientation</FieldLabel>
    <SegmentedControl
      value={settings.orientation}
      onValueChange={(chosen) => {
        settings.orientation = ORIENTATIONS.find(({ value }) => value === chosen)?.value ?? "auto";
      }}
    >
      <SegmentedControlIndicator />
      {#each ORIENTATIONS as { label, value } (value)}
        <SegmentedControlItem {value}>{label}</SegmentedControlItem>
      {/each}
    </SegmentedControl>
  </Field>
  <NumberField
    label="Margin in mm"
    less="Smaller margin"
    max={WIDEST}
    min={0}
    more="Larger margin"
    bind:value={settings.margin}
  />
  {#snippet summary()}
    {#if made > 0}
      <output class="makes">
        Makes {counted(made, "sheet")}
        in {counted(parts.length, "new file")}{looks}.
      </output>
    {/if}
    {#if unprotected.length + lost.length > 0}
      <div class="left-out">
        {#each unprotected as { files, names } (names)}
          <p>
            {#if files.length < taken.length}
              The sheets of {namesOf(files)} have
            {:else}
              {files.length === 1 ? "The new file has" : "The new files have"}
            {/if}
            no {names}.
          </p>
        {/each}
        {#each lost.slice(0, LISTED) as { files, names } (names)}
          <p>The sheets{files.length < taken.length ? ` of ${namesOf(files)}` : ""} leave out {names}.</p>
        {/each}
        {#if more > 0}
          <p>The sheets of {counted(more, "more file")} leave out something too.</p>
        {/if}
        {#if lost.length > 0}
          <p>{taken.length === 1 ? "The original keeps" : "The originals keep"} them.</p>
        {/if}
      </div>
    {/if}
  {/snippet}
</PanelForm>

<style>
.grid {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(9.25rem, 1fr));
  gap: 1rem;
}

.left-out {
  display: grid;
  gap: 0.25rem;
}
</style>
