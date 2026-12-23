<script lang="ts">
import { announce } from "@ui-sdk/core";
import { Button } from "@ui-sdk/svelte/button";
import { Tabs, TabsList, TabsPanel, TabsTab, TabsTabIcon } from "@ui-sdk/svelte/tabs";
import {
  createTooltipController,
  Tooltip,
  TooltipContent,
  type TooltipContentState,
  TooltipTrigger,
} from "@ui-sdk/svelte/tooltip";
import { onMount, tick } from "svelte";
import { MediaQuery, SvelteSet } from "svelte/reactivity";
import AddFiles from "./parts/AddFiles.svelte";
import FilePicker from "./parts/FilePicker.svelte";
import Icon from "./parts/Icon.svelte";
import InputTray from "./parts/InputTray.svelte";
import JobBar from "./parts/JobBar.svelte";
import OutputTray from "./parts/OutputTray.svelte";
import { picker } from "./parts/picker.ts";
import { ORGANIZE, PLANNED, TOOLS } from "./tools.ts";
import { workspace } from "./workspace.svelte.ts";

/** Shown beside a key of the navbar in pixels, for its focus ring. */
const ROOM = 4;

/** Its payload is the tool's label. */
const planned = createTooltipController<string>();
/** Room for a sidebar, else the results come after the tool. */
const wide = new MediaQuery("width >= 48rem", true);
let navbar: HTMLElement | undefined;
let active = $state(ORGANIZE.id);
// A tool keeps its settings once opened.
const opened = new SvelteSet([ORGANIZE.id]);

const empty = $derived(workspace.inputs.length + workspace.opening.length + workspace.results.length === 0);

/** The last element focused. */
let focused: EventTarget | null = null;
// The trays come and go; focus on what went with them moves to the Add files key that shows now.
$effect(() => {
  if (empty !== undefined && focused instanceof Element && !focused.isConnected) {
    picker.focus();
  }
});

/** Scrolls the navbar, and nothing around it, until all of `key` shows. */
function reveal(key: HTMLElement | null | undefined): void {
  if (navbar && key) {
    const start = key.offsetLeft - ROOM;
    const end = key.offsetLeft + key.offsetWidth + ROOM - navbar.clientWidth;
    navbar.scrollLeft = Math.min(start, Math.max(end, navbar.scrollLeft));
  }
}

function follow(): void {
  const id = location.hash.slice(1);
  active = (TOOLS.find((tool) => tool.id === id) ?? ORGANIZE).id;
  opened.add(active);
  tick().then(() => {
    reveal(navbar?.querySelector<HTMLElement>("[aria-selected=true]"));
  });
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
<svelte:document
  onfocusin={({ target }) => {
    focused = target;
  }}
/>

<main>
  <Tabs
    activation="manual"
    class="deck"
    data-empty={empty || undefined}
    value={active}
    onValueChange={(id) => {
      location.hash = id ?? "";
    }}
  >
    <TabsList
      aria-label="Tools"
      class="navbar"
      onfocusin={({ target }: FocusEvent) => {
        // Not on a press, whose key must stay under the pointer.
        if (target instanceof HTMLElement && target.matches(":focus-visible")) {
          reveal(target);
        }
      }}
      {@attach (list: HTMLElement) => {
        navbar = list;
      }}
    >
      {#each TOOLS as { icon, id, label } (id)}
        <TabsTab value={id}>
          <TabsTabIcon><Icon name={icon} /></TabsTabIcon>
          {label}
        </TabsTab>
      {/each}
      {#each PLANNED as { icon, id, label } (id)}
        <TooltipTrigger controller={planned} payload={label}>
          {#snippet render({ props })}
            <TabsTab {...props} value={id} disabled>
              <TabsTabIcon><Icon name={icon} /></TabsTabIcon>
              <span class="planned">{label}</span>
            </TabsTab>
          {/snippet}
        </TooltipTrigger>
      {/each}
    </TabsList>
    {#if !empty}
      <div class="sidebar">
        <InputTray />
        {#if wide.current}
          <OutputTray />
        {/if}
      </div>
    {/if}
    <div class="bench">
      {#each TOOLS as { hint, id, label, load, needs } (id)}
        <TabsPanel value={id} keepMounted={opened.has(id)}>
          <h2 tabindex="-1">{label}</h2>
          {#if (needs === "pdf" ? workspace.pdfs : workspace.images).length > 0}
            <svelte:boundary onerror={() => announce(`Cannot show ${label}`)}>
              {const Panel = $derived((await load()).default)}
              <Panel />
              {#snippet pending()}
                <p class="empty">Loading</p>
              {/snippet}
              {#snippet failed(_, reset)}
                <p class="empty">Cannot show this tool.</p>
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
            <p class="empty">
              {hint}
              {#if !empty && workspace.opening.length === 0}
                Add {needs === "pdf" ? "a PDF" : "a JPEG or PNG"} to start.
              {/if}
            </p>
          {/if}
        </TabsPanel>
      {/each}
      {#if empty}
        <AddFiles primary />
        <p class="empty">Drop PDFs, JPEGs or PNGs anywhere. Everything stays on this device.</p>
      {/if}
      <JobBar />
    </div>
    {#if !wide.current}
      <OutputTray />
    {/if}
  </Tabs>
  <Tooltip controller={planned}>
    <TooltipContent side="bottom">
      {#snippet children({ payload }: TooltipContentState<string>)}
        {#if payload}
          {payload}: not implemented yet
        {/if}
      {/snippet}
    </TooltipContent>
  </Tooltip>
  <FilePicker />
</main>
