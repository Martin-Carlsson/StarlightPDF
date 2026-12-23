<script lang="ts">
import { SvelteMap } from "svelte/reactivity";
import type { PdfInput } from "../../inputs.svelte.ts";
import InputPicker from "../../parts/InputPicker.svelte";
import { workspace } from "../../workspace.svelte.ts";
import Checker from "./Checker.svelte";
import type { Report } from "./report.ts";

/** Of the files saved, which were read in full. */
const saved = new SvelteMap<PdfInput, Report>();
const input = $derived(workspace.current);

// Lets go of files removed from the tray.
$effect(() => {
  for (const file of saved.keys()) {
    if (!workspace.pdfs.includes(file)) {
      saved.delete(file);
    }
  }
});
</script>

<InputPicker />
{#if input}
  {#key input}
    <Checker {input} {saved} />
  {/key}
{/if}
