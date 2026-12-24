<script lang="ts">
import { SegmentedControl, SegmentedControlIndicator, SegmentedControlItem } from "@ui-sdk/svelte/segmented-control";
import { desk } from "../../desk/desk.svelte.ts";
import { type DeskFile, pdfsOf, sizeOf } from "../../desk/file.ts";
import { counted } from "../../desk/names.ts";
import { type Bookmark, NAMED, outlineOf } from "../../desk/outline.ts";
import type { Size } from "../../library.ts";
import LossNote from "../../parts/LossNote.svelte";
import NumberField from "../../parts/NumberField.svelte";
import PaperField from "../../parts/PaperField.svelte";
import { LONGEST, MM, paperSize, sizeText } from "../../parts/papers.ts";
import { changeText, noted } from "../../parts/text.ts";
import { wholeProblem } from "../../parts/whole.ts";
import type { PanelProps } from "../../tools.ts";
import { LINKS, reader } from "../inside.svelte.ts";
import PanelForm from "../PanelForm.svelte";
import { fitting, resize, scaled, scalesOf } from "./resize.ts";
import { run, settings } from "./settings.svelte.ts";

const LISTED = 3;
const HUNDRED = 100;
/** In percent. */
const [SMALLEST, LARGEST] = [10, 1000];
/** A place on a page, by its coordinates (RFC 8118, 3). */
const PLACE = /^#page=(?<number>\d+)&.*,/u;
/** In points. */
const NEAR = 1;

const { close: _ }: PanelProps = $props();

const wrong = $derived(settings.mode === "percent" && wholeProblem(settings.percent, SMALLEST, LARGEST) !== undefined);
const scales = $derived(
  scalesOf(wrong ? [] : desk.targetPages, (size) =>
    settings.mode === "paper" ? fitting(size, settings.paper) : (settings.percent ?? HUNDRED) / HUNDRED,
  ),
);
const files = $derived(desk.targets.filter((file) => file.pages.some((page) => scales.has(page))));
/** What becomes of the pages, those of a size together. */
const changes = $derived([
  ...Map.groupBy(scales, ([page, scale]) => {
    const size = sizeOf(page);
    return changeText(sizeText(size), sizeText(scaled(size, scale)));
  }),
]);

const kept = $derived(wrong ? [] : desk.targetPages.filter((page) => !scales.has(page)));
/** The size of all that keep theirs, if it is one. */
const keptSize = $derived.by(() => {
  const [size, ...more] = new Set(kept.map((page) => sizeText(sizeOf(page))));
  return more.length === 0 ? size : undefined;
});

/** Whether a page of `size` leaves some of the paper free. */
function isShort(size: Size): boolean {
  const sheet = paperSize(settings.paper, size.width > size.height);
  return sheet.width - size.width > NEAR || sheet.height - size.height > NEAR;
}

const short = $derived(
  settings.mode === "paper" && [...scales].some(([page, scale]) => isShort(scaled(sizeOf(page), scale))),
);
const unread = $derived(files.flatMap(pdfsOf).filter((source) => !(reader.of(source) || reader.failed.has(source))));

/** Whether one of `bookmarks` leads to a place on a page of `file` that changes, or to one whose page is not known. */
function isPlaced(file: DeskFile, bookmarks: readonly Bookmark[]): boolean {
  return bookmarks.some(({ children, target }) => {
    const number = PLACE.exec(target)?.groups?.["number"];
    const page = file.pages[Number(number) - 1];
    return target.startsWith(NAMED) || (page && scales.has(page)) || isPlaced(file, children);
  });
}

/** Whether something may lead to a place that moves: the library does not tell where links lead. */
const misses = $derived(
  files.some(
    (file) =>
      isPlaced(file, outlineOf(file)) ||
      pdfsOf(file).some(
        (source) => reader.failed.has(source) || reader.of(source)?.pages.some((names) => names.has(LINKS)),
      ),
  ),
);
/** Whether a page would become longer than viewers take. */
const long = $derived(
  [...scales].some(([page, scale]) => {
    const { height, width } = scaled(sizeOf(page), scale);
    return scale > 1 && Math.max(height, width) > LONGEST + NEAR;
  }),
);
const blocked = $derived.by(() => {
  if (desk.targetPages.length === 0) {
    return "No pages to resize";
  }
  if (wrong) {
    return "Correct the percentage first";
  }
  if (long) {
    return `No side can be longer than ${Math.round(LONGEST / MM)} mm`;
  }
  if (scales.size > 0) {
    return unread.length > 0 ? "Looking for links" : null;
  }
  return run.told?.done?.join(" ") ?? "Nothing to change";
});

$effect(() => {
  for (const source of unread) {
    reader.read(source).catch(reportError);
  }
});

async function apply(): Promise<void> {
  const [given, changed] = [files, scales];
  await run.start(
    "Resizing",
    async (job) => resize(job, given, changed),
    ({ failed, made }) => {
      if (made.size === 0) {
        return { failed };
      }
      const pages = [...made.keys()].flatMap((file) => file.pages.filter((page) => changed.has(page))).length;
      const note = noted(`Resized ${counted(pages, "page")}`, [...made.keys()]);
      desk.swap(new Map([...made].map(([file, one]) => [file, [one]])), note);
      return { done: [`${note}.`], failed };
    },
  );
}
</script>

<PanelForm action="Resize now" {blocked} changes={files} onApply={apply} {run}>
  <SegmentedControl
    aria-label="Resize to"
    value={settings.mode}
    onValueChange={(chosen) => {
      settings.mode = chosen === "percent" ? "percent" : "paper";
    }}
  >
    <SegmentedControlIndicator />
    <SegmentedControlItem value="paper">Fit paper</SegmentedControlItem>
    <SegmentedControlItem value="percent">Percent</SegmentedControlItem>
  </SegmentedControl>
  {#if settings.mode === "paper"}
    <PaperField bind:value={settings.paper} />
  {:else}
    <NumberField
      label="Percent"
      less="Smaller"
      max={LARGEST}
      min={SMALLEST}
      more="Larger"
      bind:value={settings.percent}
    />
  {/if}
  {#snippet summary()}
    {#if changes.length + kept.length > 0}
      <output class="makes">
        {#each changes.slice(0, LISTED) as [change, pages] (change)}
          <p>{counted(pages.length, "page")}: {change}</p>
        {/each}
        {#if changes.length > LISTED}
          <p>{counted(changes.length - LISTED, "more size")}.</p>
        {/if}
        {#if kept.length > 0}
          <p>{counted(kept.length, "page")} {kept.length === 1 ? "stays" : "stay"} {keptSize ?? "as they are"}.</p>
        {/if}
        {#if short}
          <p class="hint">Pages keep their proportions, so some are smaller than the paper.</p>
        {/if}
        {#if misses}
          <p class="hint may-miss">Bookmarks and links to a place on a resized page may miss it.</p>
        {/if}
      </output>
    {/if}
    <LossNote {files} />
  {/snippet}
</PanelForm>

<style>
.makes {
  display: grid;
  gap: 0.25rem;
}
</style>
