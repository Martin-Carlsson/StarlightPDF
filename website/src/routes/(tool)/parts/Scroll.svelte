<script lang="ts">
import {
  ScrollArea,
  ScrollAreaContent,
  ScrollAreaScrollbar,
  ScrollAreaThumb,
  ScrollAreaViewport,
} from "@ui-sdk/svelte/scroll-area";
import type { Snippet } from "svelte";

// The part of a dialog that scrolls, with a bar that shows whenever some of it is out of sight.

const { children }: { children: Snippet } = $props();
</script>

<ScrollArea class="scroll" type="auto">
  <ScrollAreaViewport class="scroll-view">
    <ScrollAreaContent class="scroll-content">{@render children()}</ScrollAreaContent>
  </ScrollAreaViewport>
  <ScrollAreaScrollbar orientation="vertical"><ScrollAreaThumb /></ScrollAreaScrollbar>
</ScrollArea>
