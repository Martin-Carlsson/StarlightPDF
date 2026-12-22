<script lang="ts" module>
import { createColorScheme, createLocalStorage } from "@ui-sdk/core";

// One for the page, so a remount keeps a choice that blocked storage could not save. app.html's script reads the
// same key before the first paint.
const scheme = createColorScheme({ global: true, storage: createLocalStorage("starlightpdf:color-scheme") });
</script>

<script lang="ts">
import { onMount } from "svelte";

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
  <svg class="moon" viewBox="0 0 16 16" aria-hidden="true">
    <path d="M13.5 9.5A5.5 5.5 0 0 1 6.5 2.5a5.5 5.5 0 1 0 7 7Z" />
  </svg>
  <svg class="sun" viewBox="0 0 16 16" aria-hidden="true">
    <circle cx="8" cy="8" r="2.75" />
    <path
      d="M8 1.5v1.25M8 13.25v1.25M1.5 8h1.25M13.25 8h1.25M3.4 3.4l.9.9M11.7 11.7l.9.9M3.4 12.6l.9-.9M11.7 4.3l.9-.9"
    />
  </svg>
</button>
