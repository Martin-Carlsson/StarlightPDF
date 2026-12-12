<script lang="ts">
const { data } = $props();
</script>

<svelte:head>
  <title>Documentation · StarlightPDF</title>
  <meta name="description" content="Documentation for StarlightPDF, an open-source PDF library.">
</svelte:head>

<main>{@html data.html}</main>
