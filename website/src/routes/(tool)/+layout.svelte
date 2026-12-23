<script lang="ts">
import "../../site.css";
import { PUBLIC_STARS } from "$app/env/public";
import GitHub from "../../GitHub.svelte";
import ThemeToggle from "../../ThemeToggle.svelte";

const { children } = $props();
</script>

<header class="flex items-center gap-2 p-4">
  <nav class="flex-1"><a href="/docs" data-sveltekit-reload>Documentation</a></nav>
  <GitHub count={PUBLIC_STARS} />
  <ThemeToggle />
</header>
{@render children()}
