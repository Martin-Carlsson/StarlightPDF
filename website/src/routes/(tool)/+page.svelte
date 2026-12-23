<script lang="ts">
import { announce } from "@ui-sdk/core";
import { Button } from "@ui-sdk/svelte/button";
import { Tabs, TabsList, TabsPanel, TabsTab, TabsTabIcon } from "@ui-sdk/svelte/tabs";
import { createTooltipController, Tooltip, TooltipContent, TooltipTrigger } from "@ui-sdk/svelte/tooltip";
import { onMount } from "svelte";
import { MediaQuery, SvelteSet } from "svelte/reactivity";
import Icon from "./parts/Icon.svelte";
import InputTray from "./parts/InputTray.svelte";
import JobBar from "./parts/JobBar.svelte";
import OutputTray from "./parts/OutputTray.svelte";
import { ORGANIZE, PLANNED, TOOLS } from "./tools.ts";
import { workspace } from "./workspace.svelte.ts";

const planned = createTooltipController();
const wide = new MediaQuery("width >= 48rem", true);
let active = $state(ORGANIZE.id);
// A tool keeps its settings once opened.
const opened = new SvelteSet([ORGANIZE.id]);

function follow(): void {
  const id = location.hash.slice(1);
  active = (TOOLS.find((tool) => tool.id === id) ?? ORGANIZE).id;
  opened.add(active);
}

onMount(follow);
</script>

<svelte:head>
  <title>StarlightPDF</title>
  <meta
    name="description"
    content="Merge, split, compress, redact and repair PDFs in your browser. Nothing leaves your device."
  >
</svelte:head>

<svelte:window onhashchange={follow} />

<main>
  <Tabs
    activation="manual"
    class="deck"
    orientation={wide.current ? "vertical" : "horizontal"}
    value={active}
    onValueChange={(id) => {
      location.hash = id ?? "";
    }}
  >
    <TabsList aria-label="Tools" class="keypad">
      {#each TOOLS as { icon, id, label } (id)}
        <TabsTab value={id}>
          <TabsTabIcon><Icon name={icon} /></TabsTabIcon>
          {label}
        </TabsTab>
      {/each}
      <span class="legend" aria-hidden="true">Not possible yet</span>
      {#each PLANNED as { icon, id, label } (id)}
        <TooltipTrigger controller={planned}>
          {#snippet render({ props })}
            <TabsTab {...props} value={id} disabled>
              <TabsTabIcon><Icon name={icon} /></TabsTabIcon>
              {label}
            </TabsTab>
          {/snippet}
        </TooltipTrigger>
      {/each}
    </TabsList>
    <InputTray />
    <div class="bench">
      {#each TOOLS as { hint, id, label, load, needs } (id)}
        <TabsPanel value={id} keepMounted={opened.has(id)}>
          <h2 tabindex="-1">{label}</h2>
          <p class="hint">{hint}</p>
          {#if (needs === "pdf" ? workspace.pdfs : workspace.images).length > 0}
            <svelte:boundary onerror={() => announce(`Cannot show ${label}`)}>
              {const Panel = $derived((await load()).default)}
              <Panel />
              {#snippet pending()}
                <p class="well empty">Loading</p>
              {/snippet}
              {#snippet failed(_, reset)}
                <p class="well empty">Cannot show this tool.</p>
                <Button
                  onclick={(event) => {
                    // The key goes.
                    (event.currentTarget as HTMLElement).closest("[role=tabpanel]")?.querySelector("h2")?.focus();
                    reset();
                  }}
                >
                  Try again
                </Button>
              {/snippet}
            </svelte:boundary>
          {:else}
            <p class="well empty">Add {needs === "pdf" ? "a PDF" : "a JPEG or PNG"} to start.</p>
          {/if}
        </TabsPanel>
      {/each}
      <JobBar />
    </div>
    <OutputTray />
  </Tabs>
  <Tooltip controller={planned}>
    <TooltipContent side={wide.current ? "right" : "bottom"}>Not implemented yet</TooltipContent>
  </Tooltip>
</main>
