<script lang="ts">
import "../../site.css";
import "./tool.css";
import { OverlayHost } from "@ui-sdk/svelte/overlays";
import { PUBLIC_STARS } from "$app/env/public";
import GitHub from "../../GitHub.svelte";
import ThemeToggle from "../../ThemeToggle.svelte";
import Kept from "./console/Kept.svelte";
import Shortcuts from "./console/Shortcuts.svelte";
import Privacy from "./desk/Privacy.svelte";
import Editor from "./editor/Editor.svelte";
import FeelKeys from "./feel/FeelKeys.svelte";
import PasswordPrompt from "./parts/PasswordPrompt.svelte";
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
        <!-- The page itself tells of it (console/LoadFailure.svelte). -->
        {#snippet failed()}
          &nbsp;
        {/snippet}
      </svelte:boundary>
    </span>
    <Privacy />
    <Kept />
    <nav><a href="/docs" data-sveltekit-reload>Documentation</a></nav>
    <GitHub count={PUBLIC_STARS} />
    <div class="masthead-keys">
      <FeelKeys />
      <Shortcuts />
      <ThemeToggle />
    </div>
  </header>
  {@render children()}
</div>
<PasswordPrompt />
<Editor />
<OverlayHost />
