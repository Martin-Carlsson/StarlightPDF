<script lang="ts">
import { Tabs, TabsList, TabsPanel, TabsTab } from "@ui-sdk/svelte/tabs";
import { getContext } from "svelte";
import { LANGUAGE, type Language } from "./language.svelte.ts";
import type { Fence } from "./types.ts";

interface Props {
  fences: readonly Fence[];
}

const { fences }: Props = $props();
const language = getContext<Language>(LANGUAGE);
let value = $derived(fences.find(({ lang }) => lang === language.current)?.lang ?? fences[0]?.lang ?? null);
</script>

<!-- Every panel is in the page, hidden until found, for readers without JavaScript and find in page. -->
<Tabs
  class="tabs"
  {value}
  hiddenUntilFound
  onValueChange={(next, details) => {
    value = next;
    // Arrow keys choose here, a press in its click, as pressing the tab shown changes no value. Find in page only shows.
    if (next !== null && details.reason === "list-navigation") {
      language.choose(next);
    }
  }}
>
  <TabsList aria-label="Language">
    {#each fences as fence (fence.lang)}
      <TabsTab value={fence.lang} onclick={() => language.choose(fence.lang)}>{fence.label}</TabsTab>
    {/each}
  </TabsList>
  {#each fences as fence (fence.lang)}
    <TabsPanel value={fence.lang} keepMounted>{@html fence.html}</TabsPanel>
  {/each}
</Tabs>
