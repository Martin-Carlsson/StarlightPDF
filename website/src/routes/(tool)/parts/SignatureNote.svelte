<script lang="ts">
import { type DeskFile, pdfsOf } from "../desk/file.ts";
import { namesOf } from "./text.ts";

/** Those that would change. */
const { files }: { files: readonly DeskFile[] } = $props();
const signed = $derived(files.filter((file) => pdfsOf(file).some((source) => source.signed)));
</script>

{#if signed.length > 0}
  <p class="signature-note">Breaks the signatures of {namesOf(signed)}.</p>
{/if}

<style>
.signature-note {
  overflow-wrap: anywhere;
}
</style>
