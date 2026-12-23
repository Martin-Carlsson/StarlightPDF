<script lang="ts">
import { Button } from "@ui-sdk/svelte/button";
import { pagesOf, type Viewable } from "../previews.ts";
import { viewFile } from "../viewer.svelte.ts";
import PageImage from "./PageImage.svelte";

// The first page of a file in a tray, which opens the viewer if there is a page to see.
const { file }: { file: Viewable } = $props();
</script>

{#if pagesOf(file) === 0 || (file.kind === "pdf" && file.locked)}
  <span class="thumb"><PageImage {file} /></span>
{:else}
  <Button class="thumb" aria-label={`View ${file.name}`} onclick={() => viewFile(file)}><PageImage {file} /></Button>
{/if}
