<script lang="ts">
import Tip from "../parts/Tip.svelte";
import { desk } from "./desk.svelte.ts";
import { keeper } from "./keep.svelte.ts";
import { removal } from "./remove-all.ts";

// The key that removes all files, while there are any that it may, here or on the device.

/** Why they cannot be removed now; null if they can. */
const busy = $derived(desk.busy ?? (desk.opening.length > 0 || keeper.busy ? "Busy: files are being read" : null));
</script>

{#if desk.files.length > 0 || (keeper.holds && !keeper.isNewer)}
  <Tip class="remove-all-key" label="Remove all files" onclick={() => removal.open()} plain why={busy}>
    Remove all files
  </Tip>
{/if}
