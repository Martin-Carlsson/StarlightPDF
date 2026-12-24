<script lang="ts">
import { onMount } from "svelte";
import { page } from "$app/state";
import { passLaunched } from "../launch.ts";

onMount(passLaunched);
</script>

<svelte:head>
  <title>{page.status} {page.error?.message} · StarlightPDF</title>
</svelte:head>

<main>
  <h1>{page.status} {page.error?.message}</h1>
  <a href="/" data-sveltekit-reload>StarlightPDF</a>
</main>
