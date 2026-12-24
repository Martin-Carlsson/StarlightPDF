<script lang="ts">
import "../../site.css";
import "./layout.css";
import "./shell.css";
import "./prose.css";
import "./code.css";
import list from "@phosphor-icons/core/regular/list.svg?raw";
import { Drawer, DrawerBackdrop, DrawerContent, DrawerTitle, DrawerTrigger } from "@ui-sdk/svelte/drawer";
import { onMount, setContext } from "svelte";
import { PUBLIC_STARS } from "$app/env/public";
import { afterNavigate, goto } from "$app/navigation";
import { page } from "$app/state";
import GitHub from "../../GitHub.svelte";
import { icon } from "../../icon.ts";
import { passLaunched } from "../../launch.ts";
import ThemeToggle from "../../ThemeToggle.svelte";
import { LANGUAGE, Language } from "./language.svelte.ts";
import Search from "./Search.svelte";
import Sidebar from "./Sidebar.svelte";

const { children } = $props();
// In place: no history entry, scroll or focus change.
const language = new Language((url) => goto(url, { replace: true, shallow: true }));
setContext(LANGUAGE, language);
let menu = $state(false);

onMount(() => {
  language.restore(page.url);
  passLaunched();
});
afterNavigate(() => {
  menu = false;
  // The shell's links name the language; the pages' own do not.
  language.carry();
});
</script>

<svelte:head>
  <script type="module" src="/heal.js"></script>
</svelte:head>

<a class="skip" href="#content">Skip to content</a>
<header class="site-header">
  <div class="header-inner">
    <Drawer bind:open={menu} side="left">
      <DrawerTrigger class="menu-trigger" aria-label="Menu"> {@html icon(list)} </DrawerTrigger>
      <DrawerBackdrop class="backdrop" />
      <DrawerContent class="menu">
        <DrawerTitle class="sr-only">Menu</DrawerTitle>
        <nav aria-label="Documentation"><Sidebar /></nav>
      </DrawerContent>
    </Drawer>
    <a class="wordmark" href="/" data-sveltekit-reload>StarlightPDF</a>
    <nav class="header-links" aria-label="Site">
      <a class="header-link" href={language.href("/docs")}>Docs</a>
    </nav>
    <div class="header-end">
      <Search />
      <GitHub count={PUBLIC_STARS} />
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
