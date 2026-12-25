<script lang="ts" module>
import { createColorScheme, createLocalStorage } from "@ui-sdk/core";

// One for the page, so a remount keeps a choice that blocked storage could not save. app.html's script reads the
// same key before the first paint.
const scheme = createColorScheme({ global: true, storage: createLocalStorage("starlightpdf:color-scheme") });
</script>

<script lang="ts">
import moon from "@phosphor-icons/core/regular/moon.svg?raw";
import sun from "@phosphor-icons/core/regular/sun.svg?raw";
import { Tooltip, TooltipContent, TooltipTrigger } from "@ui-sdk/svelte/tooltip";
import { onMount } from "svelte";
import { icon } from "./icon.ts";

let dark = $state(false);

function show(): void {
  const { resolved, value } = scheme.get();
  document.documentElement.setAttribute(scheme.attribute, value);
  dark = resolved === "dark";
  // The colour of the window's bar, one for each scheme (app.html).
  for (const meta of document.querySelectorAll<HTMLMetaElement>("meta[name=theme-color]")) {
    const of = meta.dataset["scheme"];
    meta.media = value === "system" ? `(prefers-color-scheme: ${of})` : of === value ? "all" : "not all";
  }
}

// Follows the system, and a choice made in another tab.
onMount(() => {
  show();
  return scheme.subscribe(show);
});

function toggle(): void {
  const { resolved, system } = scheme.get();
  const next = resolved === "dark" ? "light" : "dark";
  // What the system has is no choice to keep.
  scheme.set(next === system ? "system" : next);
  show();
}
</script>

<!-- Both icons render; CSS shows the scheme there is, also before this runs. -->
<Tooltip type="description">
  <TooltipTrigger aria-label="Theme">
    {#snippet render({ props })}
      <button {...props} type="button" class="theme-toggle" data-slot="theme-toggle" onclick={toggle}>
        {@html icon(moon, "moon")}
        {@html icon(sun, "sun")}
      </button>
    {/snippet}
  </TooltipTrigger>
  <TooltipContent>{dark ? "Dark theme. Press for light." : "Light theme. Press for dark."}</TooltipContent>
</Tooltip>
