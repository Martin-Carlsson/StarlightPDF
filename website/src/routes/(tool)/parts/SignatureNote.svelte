<script lang="ts">
import { type DeskFile, pdfsOf } from "../desk/file.ts";
import { namesOf } from "./text.ts";

/** Those that would change, and of these the ones that are only added to, so that their signatures stay valid. */
const { files, kept = [] }: { files: readonly DeskFile[]; kept?: readonly DeskFile[] } = $props();
const signed = $derived(files.filter((file) => !kept.includes(file) && pdfsOf(file).some((source) => source.signed)));
</script>

{#if kept.length > 0}
  <p class="signature-note">Keeps the signatures of {namesOf(kept)}.</p>
{/if}
{#if signed.length > 0}
  <p class="signature-note">Breaks the signatures of {namesOf(signed)}.</p>
{/if}

<style>
.signature-note {
  overflow-wrap: anywhere;
}
</style>
