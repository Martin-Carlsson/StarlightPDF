<script lang="ts">
import type { ChangeDetails, ResizeHandle } from "@ui-sdk/core";
import { MediaQuery } from "svelte/reactivity";
import { type PageRef, QUARTER, sizeOf } from "../desk/file.ts";
import {
  BoardBox,
  BoardFrame,
  BoardHandle,
  BoardPage,
  type Boxes,
  type createBoardController,
  type Zoom,
} from "./board.ts";
import type { Point } from "./geometry.ts";
import PageFace from "./PageFace.svelte";
import { fateOf, type Session } from "./session.svelte.ts";

interface Props {
  controller: ReturnType<typeof createBoardController>;
  /** The `id` of what says how it works, if that shows. */
  describedby: string | undefined;
  /** Is told whether the page shows larger than it is ever drawn. */
  onBlurred: (is: boolean) => void;
  onRemove: (id: string) => void;
  onZoom: (zoom: Zoom) => void;
  page: PageRef;
  session: Session;
}

/** Of a handle in CSS pixels, as shown, at least, and of what takes hold of it at most; the larger for a finger. */
const [HANDLE, FINGER_HANDLE] = [12, 20];
const [REACH, FINGER_REACH] = [24, 44];
const CORNERS: readonly ResizeHandle[] = ["nw", "ne", "sw", "se"];

const { controller, describedby, onBlurred, onRemove, onZoom, page, session }: Props = $props();

const coarse = new MediaQuery("pointer: coarse", false);
const size = $derived(sizeOf(page));
const images = $derived(new Map(session.shown.map(({ id, image }) => [id, image])));
const turns = $derived(new Map(session.shown.map((edit) => [edit.id, edit.turns])));
let failed = $state.raw<{ readonly page: PageRef; readonly why: string } | null>(null);
/** Why the page cannot be shown. */
const failure = $derived(failed?.page === page ? failed.why : null);

/**
 * How far a handle goes along a side, `length` CSS pixels long, in the box and out of it. It is in the box, as what is
 * drawn next often starts beside it, and leaves some to move the box by; where it would be too small, it is all outside.
 */
function span(
  length: number,
  other: number,
  [handle, reach]: readonly [handle: number, reach: number],
): [number, number] {
  // Half of each side would be all of it.
  const within = Math.min(reach, length * (other > 2.5 * reach ? 1 / 2 : 1 / 3));
  return Math.max(length, other) < 3 * handle || within < handle / 3 ? [0, handle] : [within, 0];
}

function outline(area: readonly Point[]): string {
  return `M${area.map(({ x, y }) => `${x} ${y}`).join("L")}Z`;
}

function nameOf(id: string): string {
  return session.shown.find((edit) => edit.id === id)?.name ?? "New box";
}

function focus(element: SVGElement): void {
  element.focus();
  session.wanted = null;
}

/** Shows `blob` in the image. */
function pictured(blob: Blob): (element: SVGElement) => () => void {
  return (element) => {
    const url = URL.createObjectURL(blob);
    element.setAttribute("href", url);
    return () => URL.revokeObjectURL(url);
  };
}

/** Starts at the top of `_page`, or fits it again once it is turned. */
function restarted(_page: PageRef): () => void {
  return () => controller.restart();
}
</script>

{#if failure !== null}
  <p class="empty">Cannot show the page: {failure}</p>
{/if}
<BoardFrame
  class="board select-none"
  hidden={failure !== null}
  {controller}
  drawing={session.mode === "redact"}
  {size}
  label={nameOf}
  keeps={(id: string) => Boolean(images.get(id))}
  boxes={session.boxes}
  onBoxesChange={(boxes: Boxes, { reason }: ChangeDetails) => session.update(boxes, reason === "resize-key")}
  selected={session.selected}
  onSelectedChange={(selected: string | null) => {
    session.selected = selected;
    session.marked = null;
  }}
  {onRemove}
  {onZoom}
>
  <BoardPage
    aria-describedby={describedby}
    aria-label={`Page ${session.index + 1}`}
    class="board-page"
    tabindex={0}
    viewBox={`0 0 ${size.width} ${size.height}`}
    {@attach restarted(page)}
  >
    {#snippet children({ boxes, scale }: { boxes: Boxes; scale: number })}
      {#key `${page.id} ${page.source.id}`}
        <PageFace
          {page}
          pixels={scale === 0 ? 0 : (Math.max(size.width, size.height) / scale) * devicePixelRatio}
          {onBlurred}
          onOutcome={(why) => {
            failed = why === null ? null : { page, why };
          }}
        />
      {/key}
      {#each session.marks.filter((mark) => mark.page === page.id) as mark (mark.id)}
        <path
          class="mark"
          d={mark.areas.map(outline).join("")}
          data-left={mark.left ? "" : undefined}
          data-pointed={session.marked === mark.id ? "" : undefined}
        >
          <title>Mark {mark.number}, {fateOf(mark).toLowerCase()}</title>
        </path>
      {/each}
      {#each Object.entries(boxes) as [id, box] (id)}
        {const image = $derived(images.get(id))}
        {#if image}
          <!-- Turned about its middle: then its sides are swapped if they are across. -->
          {const upright = $derived((turns.get(id) ?? 0) % 2 === 0 ? box : { height: box.width, width: box.height })}
          <image
            x={box.x + (box.width - upright.width) / 2}
            y={box.y + (box.height - upright.height) / 2}
            width={upright.width}
            height={upright.height}
            transform={`rotate(${(turns.get(id) ?? 0) * QUARTER} ${box.x + box.width / 2} ${box.y + box.height / 2})`}
            class="picture"
            preserveAspectRatio="none"
            {@attach pictured(image.blob)}
          />
        {/if}
        <BoardBox
          value={id}
          aria-label={nameOf(id)}
          data-kind={image ? "image" : "box"}
          x={box.x}
          y={box.y}
          width={box.width}
          height={box.height}
        >
          {#snippet render({ props })}
            <rect {...props} {@attach session.wanted === id && focus} />
          {/snippet}
        </BoardBox>
      {/each}
      {const chosen = $derived(session.selected === null ? undefined : boxes[session.selected])}
      {#if session.selected !== null && chosen}
        {const sizes = $derived<[number, number]>(coarse.current ? [FINGER_HANDLE, FINGER_REACH] : [HANDLE, REACH])}
        {const [wide, high] = $derived([chosen.width / scale, chosen.height / scale])}
        {const [inX, outX] = $derived(span(wide, high, sizes).map((part) => part * scale) as [number, number])}
        {const [inY, outY] = $derived(span(high, wide, sizes).map((part) => part * scale) as [number, number])}
        {#each CORNERS as corner (corner)}
          {const [east, south] = $derived([corner.includes("e"), corner.includes("s")])}
          {const [width, height] = $derived([
            Math.min(inX + outX, sizes[0] * scale),
            Math.min(inY + outY, sizes[0] * scale),
          ])}
          <rect
            class="knob"
            x={east ? chosen.x + chosen.width + outX - width : chosen.x - outX}
            y={south ? chosen.y + chosen.height + outY - height : chosen.y - outY}
            {width}
            {height}
          />
          <BoardHandle
            box={session.selected}
            {corner}
            id={corner}
            x={east ? chosen.x + chosen.width - inX : chosen.x - outX}
            y={south ? chosen.y + chosen.height - inY : chosen.y - outY}
            width={inX + outX}
            height={inY + outY}
          />
        {/each}
      {/if}
    {/snippet}
  </BoardPage>
</BoardFrame>
