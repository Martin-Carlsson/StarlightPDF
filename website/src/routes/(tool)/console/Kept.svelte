<script lang="ts">
import { keeper } from "../desk/keep.svelte.ts";
import Icon from "../parts/Icon.svelte";

// Says for a moment that the files were written to the device, where no line of the display has to make room.
</script>

{#if keeper.told}
  <span class="kept">
    <Icon name="device" />
    Remembered
  </span>
{/if}
