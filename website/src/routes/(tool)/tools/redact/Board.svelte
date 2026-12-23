<script lang="ts">
import type { ResizeHandle } from "@ui-sdk/core";
import { onDestroy } from "svelte";
import { MediaQuery } from "svelte/reactivity";
import type { Point } from "./geometry.ts";
import type { Sheet } from "./pdf.ts";
import type { Redaction } from "./redaction.svelte.ts";
import { type Boxes, Redactor, RedactorBox, RedactorHandle } from "./redactor.ts";

interface Props {
  describedby: string;
  onremove: (id: string) => void;
  redaction: Redaction;
  sheet: Sheet;
}

/** Of a handle in CSS pixels, as shown. */
const HANDLE = 12;
/** Of the square that takes hold of it, by a finger the larger. */
const [REACH, FINGER_REACH] = [24, 44];
const CORNERS: readonly ResizeHandle[] = ["nw", "ne", "sw", "se"];

const { describedby, onremove, redaction, sheet }: Props = $props();

const coarse = new MediaQuery("pointer: coarse", false);
const size = $derived(sheet.size);
const url = $derived(URL.createObjectURL(sheet.image));

onDestroy(() => {
  URL.revokeObjectURL(url);
});

/** Where a handle's `reach` starts, kept on a page `limit` long. */
function onPage(start: number, reach: number, limit: number): number {
  return Math.max(0, Math.min(start, limit - reach));
}

function outline(area: readonly Point[]): string {
  return `M${area.map(({ x, y }) => `${x} ${y}`).join("L")}Z`;
}

function nameOf(id: string): string {
  const index = Object.keys(redaction.shown).indexOf(id);
  return index === -1 ? "New box" : `Box ${index + 1}`;
}

function focus(element: SVGElement): void {
  element.focus();
  redaction.wanted = null;
}
</script>

<div class="page" style:--ratio={size.width / size.height}>
  <Redactor
    aria-describedby={describedby}
    aria-label={`Page ${redaction.page + 1}`}
    class="board select-none"
    viewBox={`0 0 ${size.width} ${size.height}`}
    {size}
    label={nameOf}
    boxes={redaction.shown}
    onBoxesChange={(boxes: Boxes) => redaction.update(boxes)}
    selected={redaction.selected}
    onSelectedChange={(selected: string | null) => {
      redaction.selected = selected;
    }}
    onRemove={onremove}
  >
    {#snippet children({ boxes, scale }: { boxes: Boxes; scale: number })}
      <image href={url} width={size.width} height={size.height} preserveAspectRatio="none" />
      {#each redaction.marks.filter(({ page }) => page === redaction.page) as { areas, id, number } (id)}
        <path class="mark" d={areas.map(outline).join("")}><title>Mark {number}, already in file</title></path>
      {/each}
      {#each Object.entries(boxes) as [id, box] (id)}
        <RedactorBox value={id} aria-label={nameOf(id)} x={box.x} y={box.y} width={box.width} height={box.height}>
          {#snippet render({ props })}
            <rect {...props} {@attach redaction.wanted === id && focus} />
          {/snippet}
        </RedactorBox>
      {/each}
      {const chosen = $derived(redaction.selected === null ? undefined : boxes[redaction.selected])}
      {#if redaction.selected !== null && chosen}
        {const reach = $derived((coarse.current ? FINGER_REACH : REACH) * scale)}
        {const side = $derived(HANDLE * scale)}
        <!-- Their reach is mostly outside the box, which stays free to move. -->
        {#each CORNERS as corner (corner)}
          {const x = $derived(chosen.x + (corner.includes("e") ? chosen.width : 0))}
          {const y = $derived(chosen.y + (corner.includes("s") ? chosen.height : 0))}
          <rect class="knob" x={x - side / 2} y={y - side / 2} width={side} height={side} />
          <RedactorHandle
            box={redaction.selected}
            {corner}
            id={corner}
            x={onPage(corner.includes("w") ? x + side / 2 - reach : x - side / 2, reach, size.width)}
            y={onPage(corner.includes("n") ? y + side / 2 - reach : y - side / 2, reach, size.height)}
            width={reach}
            height={reach}
          />
        {/each}
      {/if}
    {/snippet}
  </Redactor>
</div>

<style>
.page {
  /* As large as fits with what is above and the page keys below, never letterboxed. */
  width: calc(max(24rem, 100dvh - 15rem) * var(--ratio));
  max-width: 100%;
}

/* The theme has no page to draw on; its parts are UI SDK's, so global. */
:global {
  .board {
    display: block;
    width: 100%;
    background: #ffffff;
    box-shadow:
      0 0 0 1px rgb(0 0 0 / 0.12),
      0 2px 6px var(--cast);
    cursor: crosshair;
    /* A finger draws. */
    touch-action: pinch-zoom;

    & image {
      pointer-events: none;
    }

    & .mark {
      pointer-events: none;
      fill: rgb(0 0 0 / 0.35);
      stroke: #b3400f;
      stroke-dasharray: 5 4;
      stroke-width: 2;
      vector-effect: non-scaling-stroke;
    }

    & rect[data-slot="redactor-box"] {
      cursor: move;
      fill: rgb(0 0 0 / 0.6);
      stroke: #000000;
      stroke-width: 1;
      vector-effect: non-scaling-stroke;

      &[data-selected] {
        stroke: var(--ui-primary);
        stroke-width: 2;
      }

      &:focus-visible {
        /* An outline would scale with the page. */
        outline: none;
        stroke: var(--ui-ring);
        stroke-width: 5;
      }
    }

    & .knob {
      pointer-events: none;
      fill: var(--knob);
      stroke: var(--ui-primary);
      stroke-width: 2;
      vector-effect: non-scaling-stroke;
    }

    & [data-slot="redactor-handle"] {
      cursor: nwse-resize;
      fill: transparent;

      &:is([data-corner="ne"], [data-corner="sw"]) {
        cursor: nesw-resize;
      }
    }
  }
}
</style>
