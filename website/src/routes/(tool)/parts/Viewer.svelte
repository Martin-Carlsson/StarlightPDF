<script lang="ts">
import {
  Dialog,
  DialogBackdrop,
  DialogClose,
  DialogContent,
  type DialogContentState,
  DialogTitle,
} from "@ui-sdk/svelte/dialog";
import { type View, viewDialog } from "../viewer.svelte.ts";
import Icon from "./Icon.svelte";
import Pager from "./Pager.svelte";
import Stage from "./Stage.svelte";

/** Where each key turns to, from page `at` of `count`. */
const TURNS: Readonly<Record<string, (at: number, count: number) => number>> = {
  ArrowLeft: (at) => at - 1,
  ArrowRight: (at) => at + 1,
  End: (_, count) => count - 1,
  Home: () => 0,
  PageDown: (at) => at + 1,
  PageUp: (at) => at - 1,
};

function turn(event: KeyboardEvent): void {
  const shown = viewDialog.getPayload();
  const target = TURNS[event.key];
  if (shown && target) {
    event.preventDefault();
    shown.turnTo(target(shown.at, shown.leaves.length));
  }
}
</script>

<Dialog controller={viewDialog}>
  <DialogBackdrop />
  <DialogContent class="viewer" initialFocus="content" onkeydown={turn}>
    {#snippet children({ payload }: DialogContentState<View>)}
      {const leaf = $derived(payload?.leaves[payload.at])}
      {#if payload && leaf}
        <header>
          <DialogTitle>{leaf.name}</DialogTitle>
          <DialogClose aria-label="Close"><Icon name="close" /></DialogClose>
        </header>
        <Stage {leaf} />
        {#if payload.leaves.length > 1}
          <Pager count={payload.leaves.length} page={payload.at} onTurn={(index) => payload.turnTo(index)} />
        {/if}
      {/if}
    {/snippet}
  </DialogContent>
</Dialog>
