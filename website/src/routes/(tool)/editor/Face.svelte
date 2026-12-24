<svelte:options namespace="svg" />

<script lang="ts">
import type { ResizeBox } from "@ui-sdk/core";
import { QUARTER } from "../desk/file.ts";
import { type Content, type Family, NOTE, pathOf, unboxed } from "./edits.ts";
import type { Point } from "./geometry.ts";
import type { Layout } from "./typeset.ts";

// What an edit looks like on its page, as it is applied.
interface Props {
  box: ResizeBox;
  content: Content;
  /** Of a text, once it is known. */
  layout?: Layout | undefined;
  /** The clockwise quarter turns of what it shows. */
  turns: number;
}

/** As wide as the library's; the browser may have others of the same widths. */
const FONTS: Readonly<Record<Family, string>> = {
  Courier: "'Courier New', Courier, 'Liberation Mono', monospace",
  Helvetica: "Helvetica, Arial, 'Liberation Sans', sans-serif",
  Times: "'Times New Roman', Times, 'Liberation Serif', serif",
};
/** How far up a line of text strikes it out, and how thick such a line is, of its height. */
const [MIDDLE, THIN] = [0.45, 1 / 16];

const { box, content, layout, turns }: Props = $props();
/** Where it is before it is turned about its middle: then its sides are swapped if they are across. */
const upright = $derived.by(() => {
  const { height, width } = turns % 2 === 0 ? box : { height: box.width, width: box.height };
  return { height, width, x: box.x + (box.width - width) / 2, y: box.y + (box.height - height) / 2 };
});
const turned = $derived(`rotate(${turns * QUARTER} ${box.x + box.width / 2} ${box.y + box.height / 2})`);

/** Shows `blob` in the image. */
function pictured(blob: Blob): (element: SVGElement) => () => void {
  return (element) => {
    const url = URL.createObjectURL(blob);
    element.setAttribute("href", url);
    return () => URL.revokeObjectURL(url);
  };
}

function between(one: Point = { x: 0, y: 0 }, other: Point = one, share = 0): Point {
  return { x: one.x + (other.x - one.x) * share, y: one.y + (other.y - one.y) * share };
}

/** The area that a marking covers on one line, whose `corners` are as its text runs: top left, right, then bottom. */
function area([topLeft, topRight, bottomLeft, bottomRight]: readonly Point[], markup: string): string {
  const [high, low] = markup === "Highlight" ? [1, 0] : markup === "Underline" ? [THIN, 0] : [MIDDLE + THIN, MIDDLE];
  return [
    between(bottomLeft, topLeft, high),
    between(bottomRight, topRight, high),
    between(bottomRight, topRight, low),
    between(bottomLeft, topLeft, low),
  ]
    .map(({ x, y }) => `${x},${y}`)
    .join(" ");
}
</script>

{#if content.kind === "image"}
  <image
    {...upright}
    transform={turned}
    class="picture"
    preserveAspectRatio="none"
    {@attach pictured(content.image.blob)}
  />
{:else if content.kind === "text"}
  <g
    class="face"
    transform={turned}
    fill={content.color}
    font-family={FONTS[content.family]}
    font-size={content.size}
    font-style={content.italic ? "italic" : "normal"}
    font-weight={content.bold ? 700 : 400}
  >
    {#each layout?.words ?? [] as word, index (index)}
      <text
        x={upright.x + word.x}
        y={upright.y + word.baseline}
        textLength={word.width}
        lengthAdjust="spacingAndGlyphs"
      >
        {word.text}
      </text>
    {/each}
  </g>
{:else if content.kind === "shape"}
  <path
    class="face"
    d={pathOf(content, box, turns)}
    fill={content.shape === "line" || content.shape === "pen" ? "none" : (content.fill ?? "none")}
    stroke={content.color}
    stroke-width={content.width}
  />
{:else if content.kind === "marking"}
  {#each content.quads as quad, index (index)}
    <polygon
      class={["face", content.markup === "Highlight" && "lit"]}
      points={area(unboxed(quad, box, turns), content.markup)}
      fill={content.color}
    />
  {/each}
{:else if content.kind === "note"}
  <g class="face" transform={`translate(${box.x} ${box.y})`}>
    <rect
      x={0.5}
      y={0.5}
      width={NOTE - 1}
      height={NOTE - 1}
      rx={1}
      fill={content.color}
      stroke="#000000"
      stroke-width={1}
    />
    <path d="M4 6H16M4 10H16M4 14H11" stroke="#000000" stroke-width={1} />
  </g>
{:else if content.kind === "box"}
  <rect class="still" x={box.x} y={box.y} width={box.width} height={box.height} />
{/if}
