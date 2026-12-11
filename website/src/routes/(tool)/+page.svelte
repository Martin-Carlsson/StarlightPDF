<script lang="ts">
import { Button } from "@ui-sdk/svelte/button";
import Version from "./Version.svelte";
</script>

<svelte:head>
  <title>StarlightPDF</title>
  <meta name="description" content="StarlightPDF, an open-source PDF library, running in your browser.">
</svelte:head>

<main class="p-4">
  <Button class="rounded-md border px-3 py-1">
    <svelte:boundary>
      <Version />
      {#snippet pending()}
        Loading
      {/snippet}
    </svelte:boundary>
  </Button>
</main>
