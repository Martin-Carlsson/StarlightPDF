<script lang="ts">
import { createVirtualizer, type VirtualItem } from "@ui-sdk/core";
import { Toolbar, ToolbarButton } from "@ui-sdk/svelte/toolbar";
import { tick, untrack } from "svelte";
import type { PdfInput } from "../inputs.svelte.ts";
import { viewFile } from "../viewer.svelte.ts";
import PageImage from "./PageImage.svelte";

interface Props {
  file: PdfInput;
  /** The indexes of the pages a tool takes; unset marks none. */
  picked?: ReadonlySet<number> | undefined;
  /** What starts at a page, by its index. */
  starts?: ReadonlyMap<number, string> | undefined;
}

/** The width in pixels of a page with the space around it, and of the gap before what starts. */
const [CELL, GAP] = [104, 16];

const { file, picked, starts }: Props = $props();
const count = $derived(file.pages ?? 0);
let row: HTMLElement | undefined = $state();
let items: readonly VirtualItem[] = $state.raw([]);
let width = $state(0);
/** The page that has the tab stop, which stays rendered. */
let focused = 0;

function gapOf(index: number): number {
  return index > 0 && starts?.has(index) ? GAP : 0;
}

const pages = createVirtualizer({
  count: () => count,
  estimate: (index) => CELL + gapOf(index),
  horizontal: true,
  keep: () => [focused],
});

function connected(scroller: HTMLElement): () => void {
  return untrack(() => {
    const unsubscribe = pages.subscribe(() => {
      items = pages.items();
      width = pages.size();
    });
    const disconnect = pages.connect(scroller);
    return () => {
      disconnect();
      unsubscribe();
    };
  });
}

$effect(() => {
  if (count > 0 || starts) {
    pages.reset();
  }
});

function nameOf(index: number): string {
  const started = starts?.get(index);
  const left = picked && !picked.has(index) ? ", left out" : "";
  return `Page ${index + 1}${started === undefined ? left : `, ${started} starts`}`;
}

/** Home and End reach pages that are not rendered. */
async function jump(event: KeyboardEvent): Promise<void> {
  if (event.key !== "Home" && event.key !== "End") {
    return;
  }
  event.preventDefault();
  focused = event.key === "Home" ? 0 : count - 1;
  pages.scrollToIndex(focused);
  pages.refresh();
  await tick();
  row?.querySelector<HTMLElement>(`[data-index="${focused}"] button`)?.focus();
}
</script>

{#if file.locked}
  <div class="strip-locked"><PageImage {file} /></div>
{:else}
  <Toolbar aria-label={`Pages of ${file.name}`} class="strip" onkeydown={jump} {@attach connected}>
    <div bind:this={row} class="strip-row" data-starts={starts ? "" : undefined} style:width={`${width}px`}>
      {#each items as { index, start } (index)}
        <div
          class="strip-page"
          data-index={index}
          data-picked={picked?.has(index) || undefined}
          data-out={(picked && !picked.has(index)) || undefined}
          style:width={`${CELL}px`}
          style:left={`${start + gapOf(index)}px`}
        >
          <span class="strip-start" title={starts?.get(index)}>{starts?.get(index)}</span>
          <ToolbarButton
            class="thumb"
            aria-label={nameOf(index)}
            onclick={() => viewFile(file, index)}
            onfocus={() => {
              focused = index;
            }}
          >
            <PageImage {file} page={index} />
          </ToolbarButton>
          <span class="strip-number">{index + 1}</span>
        </div>
      {/each}
    </div>
  </Toolbar>
{/if}
