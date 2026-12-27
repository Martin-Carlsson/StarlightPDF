<script lang="ts">
import { untrack } from "svelte";
import { type PageRef, QUARTER, sizeOf } from "../desk/file.ts";
import { placeImage } from "../desk/place.ts";
import type { Size } from "../library.ts";
import { type Outcome, previews } from "../previews.ts";
import type { Retype } from "./retype.ts";

interface Props {
  /** Is told whether the page shows larger than it is ever drawn. */
  onBlurred: (is: boolean) => void;
  /** Is told why the page cannot be shown at any size; null once it can. */
  onOutcome: (why: string | null) => void;
  page: PageRef;
  /** The longer side in pixels it shows at; 0 until that is known. */
  pixels: number;
  /** What is typed in place of its paragraphs. */
  retypes: readonly Retype[];
  /** Its size without its crop, in points before it is turned, to show it so; null to show it as it is. */
  whole: Size | null;
}

/** The longer side of its image in pixels: one of these, so that a little zoom makes no new one; more is slow and large. */
const SIDES = [850, 1200, 1700, 2400, 3400, 4800, 6700];
/** How long a zoom rests before the page is made sharper, in milliseconds. */
const REST = 200;

const { onBlurred, onOutcome, page, pixels, retypes, whole }: Props = $props();
const { index, paper, source, turns } = $derived(page);
const size = $derived(whole ?? source.sizes[index] ?? { height: 1, width: 1 });
/** In points, before it is turned. */
const { box, page: sheet } = $derived(
  source.kind === "image" ? placeImage(size, paper) : { box: { ...size, x: 0, y: 0 }, page: size },
);
const shown = $derived(
  whole === null ? sizeOf(page) : turns % 2 === 0 ? whole : { height: whole.width, width: whole.height },
);
/** From which side on it cannot be made. */
let failing = $state(Number.POSITIVE_INFINITY);
const sides = $derived(SIDES.filter((one) => one < failing));
const side = $derived(pixels === 0 ? 0 : (sides.find((least) => least >= pixels) ?? sides.at(-1) ?? 0));
/** What tells `retypes` apart. */
const typed = $derived(JSON.stringify(retypes));
/** The last that could be made. */
let large: string | undefined = $state.raw();
/** Shown meanwhile. */
const small = $derived(source.kind === "blank" || whole ? undefined : previews.made(source, index));
const url = $derived(large ?? small);

function take(made: Outcome, fit: number): void {
  if ("url" in made) {
    large = made.url;
    onOutcome(null);
    return;
  }
  failing = fit;
  if (fit === SIDES[0] && !url) {
    onOutcome(made.why);
  }
}

$effect(() => {
  onBlurred(source.kind !== "blank" && pixels > (sides.at(-1) ?? 0));
});

$effect(() => {
  const [wanted, at, fit, uncropped] = [source, index, side, whole !== null];
  const its = typed === "[]" ? [] : untrack(() => retypes);
  if (wanted.kind === "blank" || fit === 0) {
    return;
  }
  let stop: (() => void) | undefined;
  const timer = setTimeout(
    () => {
      stop = previews.watch(wanted, at, { fit, retypes: its, whole: uncropped }, (made) => take(made, fit));
    },
    untrack(() => large) ? REST : 0,
  );
  return () => {
    clearTimeout(timer);
    stop?.();
  };
});
</script>

<g
  pointer-events="none"
  transform={`translate(${shown.width / 2} ${shown.height / 2}) rotate(${turns * QUARTER}) translate(${-sheet.width / 2} ${-sheet.height / 2})`}
>
  <rect width={sheet.width} height={sheet.height} fill="#ffffff" />
  {#if url}
    <image
      href={url}
      x={box.x}
      y={box.y}
      width={box.width}
      height={box.height}
      preserveAspectRatio="none"
      data-sharp={large ? "" : undefined}
    />
  {/if}
</g>
