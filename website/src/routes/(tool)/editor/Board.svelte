<script lang="ts">
import type { ChangeDetails, ResizeBox, ResizeHandle } from "@ui-sdk/core";
import { MediaQuery } from "svelte/reactivity";
import { type PageRef, sizeOf } from "../desk/file.ts";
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
import { boxed, type Content } from "./edits.ts";
import Face from "./Face.svelte";
import { LEAST_CROP, millimetres, type Point, type Side, sameSize, shared, sideOf } from "./geometry.ts";
import PageFace from "./PageFace.svelte";
import { fateOf, type Session } from "./session.svelte.ts";

interface Props {
  controller: ReturnType<typeof createBoardController>;
  /** The `id` of what says how it works, if that shows. */
  describedby: string | undefined;
  /** Is told whether the page shows larger than it is ever drawn. */
  onBlurred: (is: boolean) => void;
  /** Is told what to have typed or shown of what is on the page. */
  onOpen: (id: string) => void;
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

const { controller, describedby, onBlurred, onOpen, onRemove, onZoom, page, session }: Props = $props();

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
const edits = $derived(new Map(session.shown.map((edit) => [edit.id, edit])));
const held = $derived(new Map(session.held.map((one) => [one.id, one])));
const paragraphs = $derived(new Map(session.paragraphs.map((paragraph) => [paragraph.id, paragraph])));
/** What cannot be told from what it lies on, or is thinner than a pointer is exact, in points. */
const THIN = 6;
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

/** The outline of `box` and its diagonals. */
function struck({ height, width, x, y }: ResizeBox): string {
  return `M${x} ${y}h${width}v${height}h${-width}ZL${x + width} ${y + height}M${x + width} ${y}L${x} ${y + height}`;
}

function nameOf(id: string): string {
  const paragraph = paragraphs.get(id);
  if (paragraph) {
    return paragraph.says || "Emptied";
  }
  return session.mode === "crop" ? "Crop" : (edits.get(id)?.name ?? held.get(id)?.name ?? "New box");
}

/** Whether `id` stays where it is: it is on text of the page, or in the file already. */
function isFixed(id: string): boolean {
  return held.has(id) || paragraphs.has(id) || edits.get(id)?.kind === "marking";
}

/** What tells the look of `id`; `draft` is the key of what is being drawn. */
function kindOf(id: string, draft: string | null): string {
  if (session.mode === "crop") {
    return "crop";
  }
  if (id === draft) {
    return session.mode === "redact" ? "box" : "draft";
  }
  if (paragraphs.has(id)) {
    return "paragraph";
  }
  return held.has(id) ? "held" : (edits.get(id)?.kind ?? "box");
}

/** What is being drawn along `trace`, or in `box`. */
function drafted(
  trace: readonly Point[],
  box: ResizeBox,
): { readonly box: ResizeBox; readonly content: Content } | null {
  const [from, to] = [trace[0], trace.at(-1)];
  if (!(from && to)) {
    return null;
  }
  if (session.mode === "highlight") {
    const found = session.marking(from, to);
    return found && { box: found.box, content: { ...session.looks.marking, ...found, kind: "marking", text: "" } };
  }
  if (session.mode !== "draw") {
    return null;
  }
  const { shape } = session.looks.shape;
  const way = shape === "pen" ? trace : [from, to];
  const drawn = shape === "line" || shape === "pen" ? boxed(way, size) : { box, fractions: [] };
  return { box: drawn.box, content: { ...session.looks.shape, kind: "shape", points: drawn.fractions } };
}

function focus(element: SVGElement): void {
  element.focus();
  session.wanted = null;
}

/** Starts at the top of `_page`, or fits it again once it is turned or shows without its crop. */
function restarted(_page: PageRef, _whole: Size | null): () => void {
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
  drawing={!(["forms", "hand", "retype"].includes(session.mode) || (session.mode === "crop" && sheet === null))}
  draws={session.mode === "crop" ? (Object.keys(session.boxes)[0] ?? null) : null}
  {size}
  label={nameOf}
  least={session.mode === "crop" ? LEAST_CROP : undefined}
  fixed={isFixed}
  keeps={(id: string) => edits.get(id)?.kind === "image"}
  boxes={session.boxes}
  onBoxesChange={(boxes: Boxes, details: ChangeDetails) => {
    if (!session.update(boxes, details.reason === "resize-key", controller.trace())) {
      details.cancel();
    }
  }}
  onDrawn={(id: string) => {
    // What was drawn may be typed in first.
    session.wanted = session.asked === null ? id : null;
  }}
  onNudge={(id: string, by: Point, shift: boolean) => session.nudge(id, by.x + by.y, shift)}
  {onOpen}
  onPress={(id: string) => (session.mode === "forms" || paragraphs.has(id)) && onOpen(id)}
  onTap={(at: Point) => session.tap(at)}
  selected={session.selected}
  onSelectedChange={(selected: string | null, details: ChangeDetails) => {
    if (details.reason === "focus-in" && selected !== null && paragraphs.has(selected)) {
      // It is only pointed at.
      details.cancel();
      return;
    }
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
    {#snippet children({
      boxes,
      draft,
      scale,
      trace,
    }: {
      boxes: Boxes;
      draft: string | null;
      scale: number;
      trace: readonly Point[];
    })}
      {#key `${page.id} ${page.source.id} ${whole !== null}`}
        <PageFace
          {page}
          pixels={scale === 0 ? 0 : (Math.max(size.width, size.height) / scale) * devicePixelRatio}
          {onBlurred}
          retypes={session.retypesHere}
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
            <Face box={edit.box} content={edit} layout={session.layoutOf(edit)} turns={edit.turns} />
          {/each}
        {/if}
      </g>
      {#each Object.entries(boxes) as [id, box] (id)}
        {const edit = $derived(edits.get(id))}
        {const drawn = $derived(id === draft ? drafted(trace, box) : null)}
        {const kind = $derived(drawn ? "trace" : kindOf(id, draft))}
        {#if drawn}
          <Face box={drawn.box} content={drawn.content} turns={0} />
        {:else if edit && edit.kind !== "box" && session.mode !== "crop"}
          <Face {box} content={edit} layout={session.layoutOf(edit)} turns={edit.turns} />
        {/if}
        <BoardBox
          value={id}
          aria-label={nameOf(id)}
          data-all={session.mode === "crop" && sameSize(box, size) ? "" : undefined}
          data-kind={kind}
          data-paragraph={paragraphs.has(id) ? "" : undefined}
          data-problem={edit && session.problemOf(edit) !== null ? "" : undefined}
          data-thin={Math.min(box.width, box.height) < THIN ? "" : undefined}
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
      <g transform={`translate(${origin.x} ${origin.y})`}>
        {#each session.going as { box, id, name } (id)}
          <path class="going" d={struck(box)}><title>{name}, to be deleted</title></path>
        {/each}
      </g>
      {#each session.pointed as place, index (index)}
        <rect class="pointed" x={place.x} y={place.y} width={place.width} height={place.height} />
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
      {const pulled = $derived(session.mode === "crop" ? (Object.keys(boxes)[0] ?? null) : session.selected)}
      {const chosen = $derived(pulled === null ? undefined : boxes[pulled])}
      {#if pulled !== null && chosen && !isFixed(pulled) && edits.get(pulled)?.kind !== "note"}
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
              box={pulled}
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
            data-over={session.chosen?.kind === "text" ? "" : undefined}
            x={east ? chosen.x + chosen.width + outX - width : chosen.x - outX}
            y={south ? chosen.y + chosen.height + outY - height : chosen.y - outY}
            {width}
            {height}
          />
          <BoardHandle
            box={pulled}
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
