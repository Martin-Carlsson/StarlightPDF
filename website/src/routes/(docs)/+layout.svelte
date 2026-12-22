<script lang="ts">
import "./layout.css";
import "./shell.css";
import "./prose.css";
import "./code.css";
import { Drawer, DrawerBackdrop, DrawerContent, DrawerTitle, DrawerTrigger } from "@ui-sdk/svelte/drawer";
import { setContext } from "svelte";
import { afterNavigate, goto } from "$app/navigation";
import { LANGUAGE, Language } from "./language.svelte.ts";
import Search from "./Search.svelte";
import Sidebar from "./Sidebar.svelte";
import ThemeToggle from "./ThemeToggle.svelte";

const { children } = $props();
const language = new Language();
setContext(LANGUAGE, language);
let menu = $state(false);

/** Names the chosen language in the URL in place: no history entry, scroll or focus change. */
function carry(): void {
  // `page.url` misses a shallow change and `page.shallow.url` a later fragment; the address bar has both.
  const url = language.named(new URL(location.href));
  if (url !== null) {
    goto(url, { replace: true, shallow: true });
  }
}

afterNavigate(({ to, type }) => {
  menu = false;
  if (type === "enter" && to !== null) {
    language.restore(to.url);
  }
  carry();
});
$effect(() => {
  if (language.chosen !== null) {
    carry();
  }
});
</script>

<a class="skip" href="#content">Skip to content</a>
<header class="site-header">
  <div class="header-inner">
    <Drawer bind:open={menu} side="left">
      <DrawerTrigger class="menu-trigger" aria-label="Menu">
        <svg viewBox="0 0 16 16" aria-hidden="true"><path d="M2 4.5h12M2 8h12M2 11.5h12" /></svg>
      </DrawerTrigger>
      <DrawerBackdrop class="backdrop" />
      <DrawerContent class="menu">
        <DrawerTitle class="sr-only">Menu</DrawerTitle>
        <nav aria-label="Documentation"><Sidebar /></nav>
      </DrawerContent>
    </Drawer>
    <a class="wordmark" href="/" data-sveltekit-reload>StarlightPDF</a>
    <nav class="header-links" aria-label="Site">
      <a class="header-link" href="/docs">Docs</a>
    </nav>
    <div class="header-end">
      <Search />
      <a class="github" href="https://github.com/Martin-Carlsson/StarlightPDF">GitHub</a>
      <ThemeToggle />
    </div>
  </div>
</header>
<div class="shell">
  <aside class="sidebar" aria-label="Sidebar">
    <nav aria-label="Documentation"><Sidebar /></nav>
  </aside>
  <main id="content" tabindex="-1">{@render children()}</main>
</div>
