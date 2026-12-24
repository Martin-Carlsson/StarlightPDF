<script lang="ts">
import { Menu, MenuContent } from "@ui-sdk/svelte/menu";
import type { Snippet } from "svelte";
import MoveItems from "./MoveItems.svelte";

// Moves the selected pages. Its trigger is inside.
interface Props {
  children: Snippet;
  /** Runs before they are moved. */
  onMove?: () => void;
}

const { children, onMove }: Props = $props();
</script>

<Menu presentation="auto">
  {@render children()}
  <MenuContent class="move-menu"><MoveItems {...onMove ? { onMove } : {}} /></MenuContent>
</Menu>
