<script lang="ts">
import { onMount } from "svelte";
import Console from "./console/Console.svelte";
import LoadFailure from "./console/LoadFailure.svelte";
import { ready } from "./console/ready.svelte.ts";
import Desk from "./desk/Desk.svelte";
import FilePicker from "./parts/FilePicker.svelte";

onMount(async () => ready.start());
</script>

<svelte:head>
  <title>StarlightPDF</title>
  <meta
    name="description"
    content="Merge, split, compress, redact and repair PDFs in your browser. Nothing leaves your device."
  >
</svelte:head>

<main>
  <Console />
  {#if ready.state === "failed"}
    <LoadFailure />
  {:else}
    <Desk />
    <FilePicker />
  {/if}
</main>
