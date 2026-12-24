<script lang="ts">
import type { PageRef } from "../desk/file.ts";
import { type Outcome, previews, thumbnail } from "../previews.ts";
import { whenNear } from "./near.ts";

// The thumbnail of a page, which fills its parent; made only near the screen.
interface Props {
  page: PageRef;
}

const { page }: Props = $props();
let outcome: Outcome | undefined = $state.raw();
const index = $derived(page.index);
const source = $derived(page.source);

function watched(element: HTMLElement): (() => void) | undefined {
  const [wanted, at] = [source, index];
  if (wanted.kind === "blank") {
    return;
  }
  let stop: (() => void) | undefined;
  function leave(): void {
    stop?.();
    stop = undefined;
    outcome = undefined;
  }
  const unwatch = whenNear(element, (near) => {
    leave();
    if (near) {
      stop = previews.watch(wanted, at, { fit: thumbnail() }, (made) => {
        outcome = made;
      });
    }
  });
  return () => {
    unwatch();
    leave();
  };
}
</script>

<span class="page-image" data-turns={page.turns || undefined} {@attach watched}>
  {#if outcome && "url" in outcome}
    <img src={outcome.url} alt="" draggable="false">
  {/if}
</span>
