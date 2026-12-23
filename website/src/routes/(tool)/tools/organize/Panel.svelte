<script lang="ts">
import { Toolbar, ToolbarGroup } from "@ui-sdk/svelte/toolbar";
import { onDestroy, untrack } from "svelte";
import ActionKey from "../../parts/ActionKey.svelte";
import { Arranger, ArrangerItem, shifted } from "../../parts/arranger.ts";
import PageImage from "../../parts/PageImage.svelte";
import ToolbarKey from "../../parts/ToolbarKey.svelte";
import { view } from "../../viewer.svelte.ts";
import { workspace } from "../../workspace.svelte.ts";
import { assemble } from "./assemble.ts";
import { type Sheet, Sheets } from "./sheets.svelte.ts";

const TURNS = ["", ", turned right", ", upside down", ", turned left"];

const keys = $props.id();
const sheets = new Sheets();
const byId = $derived(new Map(sheets.all.map((sheet) => [sheet.id, sheet])));
const none = $derived(sheets.chosen.length === 0);

// The sheets follow the input tray, but keep the user's changes.
$effect(() => {
  const inputs = workspace.pdfs.filter((input) => !input.locked);
  untrack(() => {
    sheets.follow(inputs);
  });
});
onDestroy(() => {
  sheets.clear();
});

function nameOf({ name, turns }: Sheet): string {
  return `${name}${TURNS[turns]}`;
}

function shift(by: -1 | 1): void {
  sheets.order(shifted(sheets.ids, new Set(sheets.selected), by));
}
/** Opens the viewer on a sheet, among all as they are arranged. */
function show(id: string): void {
  view(
    () => sheets.all.map(({ index, input, name, turns, ...size }) => ({ file: input, name, page: index, size, turns })),
    sheets.ids.indexOf(id),
  );
}
</script>

<Toolbar aria-label="Pages">
  <ToolbarGroup>
    <ToolbarKey
      icon="select"
      label={sheets.chosen.length === sheets.all.length && !none ? "Select none" : "Select all"}
      disabled={sheets.all.length === 0}
      onclick={() => {
        sheets.selected = sheets.chosen.length === sheets.all.length ? [] : sheets.ids;
      }}
    />
    <ToolbarKey
      icon="eye"
      label="View"
      disabled={none}
      onclick={() => {
        const [first] = sheets.chosen;
        if (first) {
          show(first.id);
        }
      }}
    />
  </ToolbarGroup>
  <ToolbarGroup>
    <ToolbarKey icon="previous" label="Move earlier" disabled={none} onclick={() => shift(-1)} />
    <ToolbarKey icon="later" label="Move later" disabled={none} onclick={() => shift(1)} />
  </ToolbarGroup>
  <ToolbarGroup>
    <ToolbarKey icon="rotate-left" label="Rotate left" disabled={none} onclick={() => sheets.turn(-1)} />
    <ToolbarKey icon="rotate-right" label="Rotate right" disabled={none} onclick={() => sheets.turn(1)} />
  </ToolbarGroup>
  <ToolbarGroup>
    <ToolbarKey icon="duplicate" label="Duplicate" disabled={none} onclick={() => sheets.duplicate()} />
    <ToolbarKey icon="blank" label="Add blank page" onclick={() => sheets.addBlank()} />
    <ToolbarKey icon="delete" label="Delete" disabled={none} onclick={() => sheets.remove(sheets.selected)} />
  </ToolbarGroup>
</Toolbar>
<Arranger
  aria-describedby={keys}
  aria-label="Pages"
  class="sheets"
  label={(id: string) => byId.get(id)?.name ?? ""}
  onOpen={show}
  onRemove={(ids: string[]) => sheets.remove(ids)}
  onSelectedChange={(ids: string[]) => {
    sheets.selected = ids;
  }}
  onValueChange={(ids: string[]) => sheets.order(ids)}
  selected={[...sheets.selected]}
  value={sheets.ids}
>
  {#snippet children({ order }: { order: string[] })}
    {#each order as id, index (id)}
      {const sheet = $derived(byId.get(id))}
      {#if sheet}
        <ArrangerItem class="sheet select-none" {index} value={id} aria-label={nameOf(sheet)}>
          <span class="sheet-frame">
            <span
              class="paper"
              data-turns={sheet.turns}
              data-wide={sheet.width > sheet.height || undefined}
              style:aspect-ratio={`${sheet.width} / ${sheet.height}`}
            >
              {#if sheet.input}
                <PageImage file={sheet.input} page={sheet.index} />
              {/if}
            </span>
          </span>
          <span class="sheet-caption">{sheet.input ? `${sheet.input.name} · ${sheet.index + 1}` : sheet.name}</span>
        </ArrangerItem>
      {/if}
    {/each}
  {/snippet}
</Arranger>
<p class="hint" id={keys}>
  Drag to reorder, double-click to view. On the keyboard, Space selects, Enter picks up and drops, Delete removes.
</p>
<div class="actions">
  <ActionKey
    icon="extract"
    label="Extract"
    disabled={none}
    task={async (job) => workspace.addResult("extracted.pdf", await assemble(job, sheets.chosen))}
  />
  <ActionKey
    icon="merge"
    label="Merge"
    primary
    disabled={sheets.all.length === 0}
    task={async (job) => workspace.addResult("merged.pdf", await assemble(job, sheets.all))}
  />
</div>
