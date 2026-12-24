<script lang="ts">
import { keeper } from "../desk/keep.svelte.ts";
import Icon from "../parts/Icon.svelte";

// Says that the files are being written to the device, and for a moment that they were, where no line of the display has
// to make room.
</script>

{#if keeper.saving}
  <span class="keep-saving">Saving…</span>
{:else if keeper.told && keeper.refusal === null}
  <span class="kept">
    <Icon name="device" />
    Remembered
  </span>
{/if}
