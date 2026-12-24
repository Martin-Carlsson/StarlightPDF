<script lang="ts">
import type { DeskFile } from "../desk/file.ts";
import { lostOf } from "../desk/outline.ts";
import { listed } from "./text.ts";

const LISTED = 3;

/** Those that would be remade. */
const { files }: { files: readonly DeskFile[] } = $props();
const losing = $derived(files.filter((file) => lostOf(file).length > 0));
const more = $derived(losing.length - LISTED);
</script>

{#if losing.length > 0}
  <div class="loss-note">
    {#each losing.slice(0, LISTED) as file (file.id)}
      <p>{file.name} loses its {listed(lostOf(file))}, as its pages have changed.</p>
    {/each}
    {#if more > 0}
      <p>{more} more {more === 1 ? "file loses" : "files lose"} something too.</p>
    {/if}
  </div>
{/if}

<style>
.loss-note {
  display: grid;
  gap: 0.25rem;
  overflow-wrap: anywhere;
}
</style>
