<script lang="ts">
import type { ChangeDetails, ResizeBox, ResizeHandle } from "@ui-sdk/core";
import { MediaQuery } from "svelte/reactivity";
import { type PageRef, QUARTER, sizeOf } from "../desk/file.ts";
import type { Size } from "../library.ts";
import {
  BoardBox,
  BoardFrame,
  BoardHandle,
  BoardPage,
  BoardSide,
  type Boxes,
  type createBoardController,
  type Zoom,
} from "./board.ts";
import { LEAST_CROP, millimetres, type Point, type Side, sameSize, shared, sideOf } from "./geometry.ts";
import PageFace from "./PageFace.svelte";
import { fateOf, type Listed, type Session } from "./session.svelte.ts";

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
/** The least length of a side that shows a handle in its middle, in handles. */
const ROOM = 6;
const SIDES: readonly (readonly [side: Side, name: string])[] = [
  ["w", "Left"],
  ["n", "Top"],
  ["e", "Right"],
  ["s", "Bottom"],
];
const CORNERS: readonly ResizeHandle[] = ["nw", "ne", "sw", "se"];

const { controller, describedby, onBlurred, onRemove, onZoom, page, session }: Props = $props();

const coarse = new MediaQuery("pointer: coarse", false);
const { sheet } = $derived(session);
const size = $derived(sheet ?? sizeOf(page));
/** Where the page is on what is shown: beside its top-left only while the user crops one that has a crop. */
const origin = $derived({ x: sheet ? -sheet.x : 0, y: sheet ? -sheet.y : 0 });
/** The size without its crop, before it is turned, if the page is shown so and that is not all the same. */
const whole = $derived.by(() => {
  if (!sheet || sameSize(sheet, sizeOf(page))) {
    return null;
  }
  const { height, width } = sheet;
  return page.turns % 2 === 0 ? { height, width } : { height: width, width: height };
});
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

/** How much of a side of `box` pulls it, in points: all between the corners, less in the box than out leaves to move it. */
function strip(
  box: ResizeBox,
  side: Side,
  { corner, scale }: { readonly corner: Size; readonly scale: number },
): ResizeBox {
  const line = sideOf(box, side);
  const reach = (coarse.current ? FINGER_REACH : REACH) * scale;
  const upright = side === "e" || side === "w";
  const [inside, outside] = [Math.min(reach / 2, (upright ? box.width : box.height) / 4), reach / 4];
  const before = side === "e" || side === "s" ? inside : outside;
  return upright
    ? {
        height: line.height - 2 * corner.height,
        width: inside + outside,
        x: line.x - before,
        y: line.y + corner.height,
      }
    : { height: inside + outside, width: line.width - 2 * corner.width, x: line.x + corner.width, y: line.y - before };
}

/** Where a side is, as a screen reader says it. */
function placeOf(box: ResizeBox, side: Side): { "aria-valuenow": number; "aria-valuetext": string } {
  const { x, y } = sideOf(box, side);
  const [at, length, from] = side === "e" || side === "w" ? [x, size.width, "left"] : [y, size.height, "top"];
  return {
    "aria-valuenow": Math.round((100 * at) / length),
    "aria-valuetext": `${millimetres(at)} mm from the ${from}`,
  };
}

function outline(area: readonly Point[]): string {
  return `M${area.map(({ x, y }) => `${x} ${y}`).join("L")}Z`;
}

function nameOf(id: string): string {
  return session.mode === "crop" ? "Crop" : (session.shown.find((edit) => edit.id === id)?.name ?? "New box");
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

/** Starts at the top of `_page`, or fits it again once it is turned or shows without its crop. */
function restarted(_page: PageRef, _whole: Size | null): () => void {
  return () => controller.restart();
}
</script>

{#snippet picture(image: NonNullable<Listed["image"]>, quarters: number, box: Listed["box"])}
  <!-- Turned about its middle: then its sides are swapped if they are across. -->
  {const upright = $derived(quarters % 2 === 0 ? box : { height: box.width, width: box.height })}
  <image
    x={box.x + (box.width - upright.width) / 2}
    y={box.y + (box.height - upright.height) / 2}
    width={upright.width}
    height={upright.height}
    transform={`rotate(${quarters * QUARTER} ${box.x + box.width / 2} ${box.y + box.height / 2})`}
    class="picture"
    preserveAspectRatio="none"
    {@attach pictured(image.blob)}
  />
{/snippet}

{#if failure !== null}
  <p class="empty">Cannot show the page: {failure}</p>
{/if}
<BoardFrame
  class="board select-none"
  hidden={failure !== null}
  {controller}
  drawing={session.mode === "redact" || sheet !== null}
  draws={session.mode === "crop" ? (Object.keys(session.boxes)[0] ?? null) : null}
  {size}
  label={nameOf}
  least={session.mode === "crop" ? LEAST_CROP : undefined}
  keeps={(id: string) => Boolean(images.get(id))}
  boxes={session.boxes}
  onBoxesChange={(boxes: Boxes, { reason }: ChangeDetails) => session.update(boxes, reason === "resize-key")}
  onDrawn={(id: string) => {
    session.wanted = id;
  }}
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
    {@attach restarted(page, whole)}
  >
    {#snippet children({ boxes, scale }: { boxes: Boxes; scale: number })}
      {#key `${page.id} ${page.source.id} ${whole !== null}`}
        <PageFace
          {page}
          pixels={scale === 0 ? 0 : (Math.max(size.width, size.height) / scale) * devicePixelRatio}
          {onBlurred}
          {whole}
          onOutcome={(why) => {
            failed = why === null ? null : { page, why };
          }}
        />
      {/key}
      <g transform={`translate(${origin.x} ${origin.y})`}>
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
        {#if session.mode === "crop"}
          {#each session.shown as edit (edit.id)}
            {#if edit.image}
              {@render picture(edit.image, edit.turns, edit.box)}
            {:else}
              <rect class="still" x={edit.box.x} y={edit.box.y} width={edit.box.width} height={edit.box.height} />
            {/if}
          {/each}
        {/if}
      </g>
      {#each Object.entries(boxes) as [id, box] (id)}
        {const image = $derived(images.get(id))}
        {#if image}
          {@render picture(image, turns.get(id) ?? 0, box)}
        {/if}
        <BoardBox
          value={id}
          aria-label={nameOf(id)}
          data-all={session.mode === "crop" && sameSize(box, size) ? "" : undefined}
          data-kind={session.mode === "crop" ? "crop" : image ? "image" : "box"}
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
      {const kept = $derived(session.mode === "crop" ? Object.values(boxes)[0] : session.crop?.box)}
      {const seen = $derived(kept && shared(kept, { ...size, x: 0, y: 0 }))}
      {#if seen}
        <path
          class="cropped"
          d={`M0 0H${size.width}V${size.height}H0ZM${seen.x} ${seen.y}h${seen.width}v${seen.height}h${-seen.width}Z`}
        />
      {/if}
      <!-- A crop is there to be changed at once. -->
      {const held = $derived(session.mode === "crop" ? (Object.keys(boxes)[0] ?? null) : session.selected)}
      {const chosen = $derived(held === null ? undefined : boxes[held])}
      {#if held !== null && chosen}
        {const sizes = $derived<[number, number]>(coarse.current ? [FINGER_HANDLE, FINGER_REACH] : [HANDLE, REACH])}
        {const [wide, high] = $derived([chosen.width / scale, chosen.height / scale])}
        {const [inX, outX] = $derived(span(wide, high, sizes).map((part) => part * scale) as [number, number])}
        {const [inY, outY] = $derived(span(high, wide, sizes).map((part) => part * scale) as [number, number])}
        {#if session.mode === "crop"}
          {#each SIDES as [side, name] (side)}
            {const upright = $derived(side === "e" || side === "w")}
            {const line = $derived(sideOf(chosen, side))}
            {const knob = $derived(sizes[0] * scale)}
            <BoardSide
              box={held}
              id={side}
              {side}
              aria-label={`${name} side of crop`}
              {...placeOf(chosen, side)}
              {...strip(chosen, side, { corner: { height: inY, width: inX }, scale })}
            />
            {#if (upright ? high : wide) >= ROOM * sizes[0]}
              <rect
                class="knob"
                x={line.x + (upright ? (side === "e" ? -knob : 0) : (line.width - knob) / 2)}
                y={line.y + (upright ? (line.height - knob) / 2 : side === "s" ? -knob : 0)}
                width={knob}
                height={knob}
              />
            {/if}
          {/each}
        {/if}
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
            box={held}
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
