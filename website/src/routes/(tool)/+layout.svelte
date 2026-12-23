<script lang="ts">
import "../../site.css";
import "./tool.css";
import { OverlayHost } from "@ui-sdk/svelte/overlays";
import { PUBLIC_STARS } from "$app/env/public";
import GitHub from "../../GitHub.svelte";
import ThemeToggle from "../../ThemeToggle.svelte";
import PasswordPrompt from "./parts/PasswordPrompt.svelte";
import Viewer from "./parts/Viewer.svelte";
import Version from "./Version.svelte";

const { children } = $props();
</script>

<div class="tool">
  <header class="masthead">
    <h1>StarlightPDF</h1>
    <span class="version">
      <svelte:boundary>
        <Version />
        {#snippet pending()}
          &nbsp;
        {/snippet}
      </svelte:boundary>
    </span>
    <nav><a href="/docs" data-sveltekit-reload>Documentation</a></nav>
    <GitHub count={PUBLIC_STARS} />
    <ThemeToggle />
  </header>
  {@render children()}
</div>
<PasswordPrompt />
<Viewer />
<OverlayHost />
