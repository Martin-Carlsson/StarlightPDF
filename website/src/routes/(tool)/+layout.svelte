<script lang="ts">
import "../../site.css";
import "./tool.css";
import { OverlayHost } from "@ui-sdk/svelte/overlays";
import { onMount } from "svelte";
import { PUBLIC_STARS } from "$app/env/public";
import GitHub from "../../GitHub.svelte";
import ThemeToggle from "../../ThemeToggle.svelte";
import InstallKey from "./app/InstallKey.svelte";
import { install } from "./app/install.svelte.ts";
import { takeLaunched } from "./app/launch.ts";
import { version } from "./app/version.svelte.ts";
import Shortcuts from "./console/Shortcuts.svelte";
import Keep from "./desk/Keep.svelte";
import Privacy from "./desk/Privacy.svelte";
import Editor from "./editor/Editor.svelte";
import FeelKeys from "./feel/FeelKeys.svelte";
import PasswordPrompt from "./parts/PasswordPrompt.svelte";
import Version from "./Version.svelte";

const { children } = $props();

onMount(() => {
  version.start();
  takeLaunched();
  return install.start();
});
</script>

<svelte:head>
  <script type="module" src="/heal.js"></script>
</svelte:head>

<div class="tool">
  <header class="masthead">
    <div class="masthead-start">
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
      <nav><a href="/docs" data-sveltekit-reload>Documentation</a></nav>
      <GitHub count={PUBLIC_STARS} />
    </div>
    <Privacy />
    <div class="masthead-keys">
      <InstallKey />
      <Keep />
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
