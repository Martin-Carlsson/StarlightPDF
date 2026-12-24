<script lang="ts">
import { Listbox, ListboxItem } from "@ui-sdk/svelte/listbox";
import {
  ScrollArea,
  ScrollAreaContent,
  ScrollAreaScrollbar,
  ScrollAreaThumb,
  ScrollAreaViewport,
} from "@ui-sdk/svelte/scroll-area";
import { type PageRef, sizeOf } from "../desk/file.ts";
import { marginOf } from "../desk/place.ts";
import PageImage from "../parts/PageImage.svelte";

interface Props {
  /** The `id`s of the pages with edits. */
  edited: ReadonlySet<string>;
  onShow: (id: string) => void;
  /** Goes `by` pages on. */
  onTurn: (by: number) => void;
  pages: readonly PageRef[];
  /** The `id` of the page shown. */
  shown: string;
}

const { edited, onShow, onTurn, pages, shown }: Props = $props();

function nameOf(id: string, index: number): string {
  return edited.has(id) ? `Page ${index + 1}, edited` : `Page ${index + 1}`;
}

/** Turns one page: the list would go ten. */
function page(event: KeyboardEvent): void {
  const by = { PageDown: 1, PageUp: -1 }[event.key];
  if (by !== undefined && !(event.altKey || event.ctrlKey || event.metaKey || event.shiftKey)) {
    event.preventDefault();
    onTurn(by);
  }
}

/** Scrolls the page shown into view, but not what is around the strip, and moves the focus to it if another page has it. */
function follow(item: HTMLElement): void {
  const viewport = item.closest<HTMLElement>("[data-slot=scroll-area-viewport]");
  if (viewport) {
    if (viewport.contains(document.activeElement)) {
      item.focus({ preventScroll: true });
    }
    const [inner, outer] = [item.getBoundingClientRect(), viewport.getBoundingClientRect()];
    if (inner.left < outer.left || inner.right > outer.right) {
      viewport.scrollBy({ behavior: "instant", left: inner.left - outer.left - (outer.width - inner.width) / 2 });
    }
  }
}
</script>

<ScrollArea class="film-area" type="auto">
  <ScrollAreaViewport class="film-viewport">
    <ScrollAreaContent>
      <Listbox
        aria-label="Pages"
        class="film"
        loop={false}
        onkeydown={page}
        orientation="horizontal"
        value={shown}
        onValueChange={(id: string | null) => {
          if (id !== null) {
            onShow(id);
          }
        }}
      >
        {#each pages as ref, index (ref.id)}
          {const size = $derived(sizeOf(ref))}
          <ListboxItem
            class="film-page"
            aria-label={nameOf(ref.id, index)}
            data-edited={edited.has(ref.id) ? "" : undefined}
            value={ref.id}
            {@attach ref.id === shown && follow}
          >
            <span
              class="paper"
              style:--ratio={size.width / size.height}
              style:--margin={ref.source.kind === "image" ? marginOf(ref.paper) : 0}
            >
              <PageImage page={ref} />
            </span>
            <span class="film-number">{index + 1}</span>
          </ListboxItem>
        {/each}
      </Listbox>
    </ScrollAreaContent>
  </ScrollAreaViewport>
  <ScrollAreaScrollbar orientation="horizontal"><ScrollAreaThumb /></ScrollAreaScrollbar>
</ScrollArea>
