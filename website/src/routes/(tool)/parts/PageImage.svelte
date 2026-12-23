<script lang="ts">
import { type Outcome, previews, thumbnail, type Viewable } from "../previews.ts";
import Icon from "./Icon.svelte";
import { whenNear } from "./near.ts";

// The thumbnail of a page, which fills its parent; made only near the screen.
interface Props {
  file: Viewable;
  page?: number;
}

const { file, page = 0 }: Props = $props();
let outcome: Outcome | undefined = $state.raw();

function watched(element: HTMLElement): () => void {
  const [wanted, index] = [file, page];
  let stop: (() => void) | undefined;
  function leave(): void {
    stop?.();
    stop = undefined;
    outcome = undefined;
  }
  const unwatch = whenNear(element, (near) => {
    leave();
    if (near) {
      stop = previews.watch(wanted, index, thumbnail(), (made) => {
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

{#if file.kind === "pdf" && file.locked}
  <span class="page-image" data-locked><Icon name="lock" /></span>
{:else}
  <span class="page-image" {@attach watched}>
    {#if outcome && "url" in outcome}
      <img src={outcome.url} alt="" draggable="false">
    {/if}
  </span>
{/if}
