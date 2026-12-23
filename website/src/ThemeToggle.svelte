<script lang="ts" module>
import { createColorScheme, createLocalStorage } from "@ui-sdk/core";

// One for the page, so a remount keeps a choice that blocked storage could not save. app.html's script reads the
// same key before the first paint.
const scheme = createColorScheme({ global: true, storage: createLocalStorage("starlightpdf:color-scheme") });
</script>

<script lang="ts">
import moon from "@phosphor-icons/core/regular/moon.svg?raw";
import sun from "@phosphor-icons/core/regular/sun.svg?raw";
import { onMount } from "svelte";
import { icon } from "./icon.ts";

function show(): void {
  document.documentElement.setAttribute(scheme.attribute, scheme.get().value);
}

// Follows a choice made in another tab.
onMount(() => scheme.subscribe(show));

function toggle(): void {
  if (scheme.get().resolved === "dark") {
    scheme.set("light");
  } else {
    scheme.set("dark");
  }
  show();
}
</script>

<!-- Both icons render; CSS shows the scheme a click switches to. -->
<button type="button" class="theme-toggle" aria-label="Toggle theme" onclick={toggle}>
  {@html icon(moon, "moon")}
  {@html icon(sun, "sun")}
</button>
