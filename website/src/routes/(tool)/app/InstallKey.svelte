<script lang="ts">
import { tick } from "svelte";
import Icon from "../parts/Icon.svelte";
import Tip from "../parts/Tip.svelte";
import { install } from "./install.svelte.ts";

// The key that installs the site as an app, where the browser offers it.

/** It goes, as an offer is good for once. */
async function ask(): Promise<void> {
  await install.ask();
  await tick();
  if (document.activeElement === document.body) {
    document.querySelector<HTMLElement>(".promise-key")?.focus({ preventScroll: true });
  }
}
</script>

{#if install.offered}
  <Tip class="install-key" label="Install as an app" onclick={ask}>
    <Icon name="install" />
    Install
  </Tip>
{/if}
