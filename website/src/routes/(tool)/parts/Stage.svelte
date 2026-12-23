<script lang="ts">
import { type Outcome, previews } from "../previews.ts";
import type { Leaf } from "../viewer.svelte.ts";

interface Props {
  leaf: Leaf;
}

/** The longer side of a page's image in pixels, at most. */
const LARGEST = 2400;

const { leaf }: Props = $props();
let large: Outcome | undefined = $state.raw();
/** Shown meanwhile. */
const small = $derived(leaf.file ? previews.made(leaf.file, leaf.page) : undefined);
const url = $derived(large && "url" in large ? large.url : small);

function watched(element: HTMLElement): (() => void) | undefined {
  const { file, page } = leaf;
  if (file === null) {
    return;
  }
  const longest = Math.max(element.clientWidth, element.clientHeight) * devicePixelRatio;
  const stop = previews.watch(file, page, Math.min(LARGEST, Math.ceil(longest)), (made) => {
    large = made;
  });
  return () => {
    stop();
    large = undefined;
  };
}
</script>

<div class="stage" {@attach watched}>
  {#if leaf.file === null}
    <svg data-turns={leaf.turns} viewBox={`0 0 ${leaf.size?.width} ${leaf.size?.height}`} role="img" aria-label="Blank">
      <rect width="100%" height="100%" fill="#ffffff" />
    </svg>
  {:else if large && "why" in large}
    <p class="empty">Cannot show the page: {large.why}</p>
  {:else if url}
    <img src={url} alt={`Page ${leaf.page + 1}`} data-turns={leaf.turns}>
  {/if}
</div>
