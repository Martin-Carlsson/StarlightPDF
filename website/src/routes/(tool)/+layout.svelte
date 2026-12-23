<script lang="ts">
import "../../site.css";
import "./tool.css";
import { OverlayHost } from "@ui-sdk/svelte/overlays";
import { PUBLIC_STARS } from "$app/env/public";
import GitHub from "../../GitHub.svelte";
import ThemeToggle from "../../ThemeToggle.svelte";
import PasswordPrompt from "./parts/PasswordPrompt.svelte";
import Version from "./Version.svelte";

const { children } = $props();
</script>

<div class="device">
  <header class="faceplate">
    <h1>StarlightPDF</h1>
    <nav><a href="/docs" data-sveltekit-reload>Documentation</a></nav>
    <GitHub count={PUBLIC_STARS} />
    <ThemeToggle />
  </header>
  {@render children()}
  <footer class="baseplate">
    <svelte:boundary>
      <Version />
      {#snippet pending()}
        Loading
      {/snippet}
    </svelte:boundary>
  </footer>
</div>
<PasswordPrompt />
<OverlayHost />
