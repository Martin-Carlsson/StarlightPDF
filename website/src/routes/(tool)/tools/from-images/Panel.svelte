<script lang="ts">
import { Field, FieldLabel } from "@ui-sdk/svelte/field";
import { SegmentedControl, SegmentedControlIndicator, SegmentedControlItem } from "@ui-sdk/svelte/segmented-control";
import { Toolbar } from "@ui-sdk/svelte/toolbar";
import type { Attachment } from "svelte/attachments";
import type { ImageInput } from "../../inputs.svelte.ts";
import ActionKey from "../../parts/ActionKey.svelte";
import { Arranger, ArrangerItem, shifted } from "../../parts/arranger.ts";
import NumberField from "../../parts/NumberField.svelte";
import ToolbarKey from "../../parts/ToolbarKey.svelte";
import { workspace } from "../../workspace.svelte.ts";
import { assemble, type Layout } from "./assemble.ts";

const MAX_MARGIN = 50;
const PAPERS: readonly { label: string; value: Layout["paper"] }[] = [
  { label: "Fit image", value: "fit" },
  { label: "A4", value: "a4" },
  { label: "Letter", value: "letter" },
];

const keys = $props.id();
let arranged: readonly string[] = $state.raw([]);
let margin: number | null = $state(0);
let paper: Layout["paper"] = $state("fit");
let selected: readonly string[] = $state.raw([]);
const byId = $derived(new Map<string, ImageInput>(workspace.images.map((image) => [image.id, image])));
// The user's order, then the images added since.
const order = $derived([...new Set([...arranged, ...byId.keys()])].filter((id) => byId.has(id)));
const images = $derived(order.map((id) => byId.get(id)).filter((image) => image !== undefined));
const chosen = $derived(selected.filter((id) => byId.has(id)));

function shift(by: -1 | 1): void {
  arranged = shifted(order, new Set(chosen), by);
}

function preview(file: File): Attachment<HTMLImageElement> {
  return (image) => {
    const url = URL.createObjectURL(file);
    image.src = url;
    return () => {
      URL.revokeObjectURL(url);
    };
  };
}
</script>

<Toolbar aria-label="Images">
  <ToolbarKey icon="up" label="Move up" disabled={chosen.length === 0} onclick={() => shift(-1)} />
  <ToolbarKey icon="down" label="Move down" disabled={chosen.length === 0} onclick={() => shift(1)} />
</Toolbar>
<div class="images">
  <Arranger
    aria-describedby={keys}
    aria-label="Images"
    class="well"
    label={(id: string) => byId.get(id)?.name ?? ""}
    onSelectedChange={(ids: string[]) => {
      selected = ids;
    }}
    onValueChange={(ids: string[]) => {
      arranged = ids;
    }}
    orientation="vertical"
    selected={chosen}
    value={order}
  >
    {#snippet children({ order: shown }: { order: string[] })}
      {#each shown as id, index (id)}
        {const image = $derived(byId.get(id))}
        {#if image}
          <ArrangerItem class="chip select-none" {index} value={id} aria-label={image.name}>
            <span class="preview"><img {@attach preview(image.file)} alt="" draggable="false"></span>
            <span class="chip-name">{image.name}</span>
          </ArrangerItem>
        {/if}
      {/each}
    {/snippet}
  </Arranger>
</div>
<p class="hint" id={keys}>Drag to reorder. On the keyboard, Space selects, Enter picks up and drops.</p>
<Field>
  <FieldLabel>Page size</FieldLabel>
  <SegmentedControl
    value={paper}
    onValueChange={(value) => {
      paper = PAPERS.find((known) => known.value === value)?.value ?? "fit";
    }}
  >
    <SegmentedControlIndicator />
    {#each PAPERS as { label, value } (value)}
      <SegmentedControlItem {value}>{label}</SegmentedControlItem>
    {/each}
  </SegmentedControl>
</Field>
<NumberField
  label="Margin in millimetres"
  less="Smaller margin"
  max={MAX_MARGIN}
  min={0}
  more="Larger margin"
  bind:value={margin}
/>
<div class="actions">
  <ActionKey
    icon="from-images"
    label="Make PDF"
    primary
    task={async (job) => workspace.addResult("images.pdf", await assemble(job, images, { margin: margin ?? 0, paper }))}
  />
</div>

<style>
.images {
  width: 100%;

  & :global([data-slot="arranger"]) {
    display: grid;
    gap: 0.625rem;
  }

  & :global([data-slot="arranger-item"]) {
    grid-template-columns: 2.5rem minmax(0, 1fr);
    cursor: grab;
    /* A finger scrolls on the row and drags on its preview. */
    touch-action: pan-y;
  }

  & :global(.chip-name) {
    grid-column: 2;
  }

  & :global([data-slot="arranger-item"][data-selected]) {
    outline: 2px solid var(--ui-primary);
  }

  & :global([data-slot="arranger-item"][data-moving]) {
    opacity: 0.45;
  }
}

.preview {
  height: 2.5rem;
  touch-action: none;

  & img {
    width: 100%;
    height: 100%;
    object-fit: contain;
  }
}
</style>
