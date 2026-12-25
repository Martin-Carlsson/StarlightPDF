<script lang="ts">
import { MenuTrigger } from "@ui-sdk/svelte/menu";
import { PopoverTrigger } from "@ui-sdk/svelte/popover";
import { Toolbar, ToolbarGroup } from "@ui-sdk/svelte/toolbar";
import { MediaQuery } from "svelte/reactivity";
import { desk } from "../desk/desk.svelte.ts";
import { keepFocus } from "../desk/focus.ts";
import { openEditor } from "../editor/open.ts";
import { pickFiles } from "../parts/picker.ts";
import { TOOLS, type Tool } from "../tools.ts";
import { type Action, DELETE, DOWNLOAD, MERGE, PAGE_ACTIONS, REDO, ROTATE, UNDO, withoutPages } from "./actions.ts";
import Display from "./Display.svelte";
import { GROUPS, whyNot } from "./groups.ts";
import Key from "./Key.svelte";
import LaterMenu from "./LaterMenu.svelte";
import More from "./More.svelte";
import MoveMenu from "./MoveMenu.svelte";
import Panels from "./Panels.svelte";
import { holdPress, popover } from "./panels.ts";
import { ready } from "./ready.svelte.ts";
import { titleOf } from "./target.ts";

/** Room for every key, else a bar at the bottom has the most useful ones. */
const wide = new MediaQuery("(width >= 48rem) and (height >= 30rem)", true);
const picked = $derived(desk.chosen.length > 0);
const split = TOOLS.filter(({ id }) => id === "split");
let panelOpen = $state(false);
/** Whether the panel of Split is open: it stays beside its key. */
const working = $derived(panelOpen && popover.getPayload()?.id === "split");
/** Several files are there to be merged first of all; in the small bar that takes the place of Split. */
const merges = $derived(desk.targets.length > 1 && !working);

/** Has the display say why the disabled key pressed does nothing, as a finger gets no tooltip. */
function tell({ target }: MouseEvent): void {
  const why = target instanceof Element ? target.closest<HTMLElement>("[data-why]")?.dataset["why"] : undefined;
  if (why !== undefined) {
    desk.note = why;
  }
}
</script>

{#snippet key(action: Action, legend = action.legend)}
  <Key
    blocked={action.blocked()}
    hint={action.hint?.()}
    icon={action.icon}
    label={action.label}
    {legend}
    onclick={action.run}
    primary={action === DOWNLOAD}
    {...action.longest === undefined ? {} : { longest: action.longest }}
    {...action.shortcut === undefined ? {} : { shortcut: action.shortcut }}
  />
{/snippet}

{#snippet move()}
  <MoveMenu>
    <Key blocked={withoutPages()} icon="move" label="Move to" legend="Move">
      {#snippet trigger(props, face)}
        <MenuTrigger {...props} disabled={!picked} focusableWhenDisabled>{@render face()}</MenuTrigger>
      {/snippet}
    </Key>
  </MoveMenu>
{/snippet}

{#snippet toolKey(tool: Tool)}
  {#if tool.surface === "editor"}
    <Key
      blocked={whyNot(tool)}
      hint={titleOf(tool)}
      icon={tool.icon}
      label={tool.label}
      legend={tool.label}
      onclick={() => openEditor(tool.mode)}
    />
  {:else}
    <Key blocked={whyNot(tool)} hint={titleOf(tool)} icon={tool.icon} label={tool.label} legend={tool.label}>
      {#snippet trigger(props, face)}
        <PopoverTrigger
          {...props}
          controller={popover}
          data-tool={tool.id}
          disabled={whyNot(tool) !== null}
          focusableWhenDisabled
          payload={tool}
        >
          {@render face()}
        </PopoverTrigger>
      {/snippet}
    </Key>
  {/if}
{/snippet}

<Toolbar
  class="console"
  aria-label="Console"
  data-picked={picked && !working ? "" : undefined}
  data-layout={wide.current ? "bar" : "dock"}
  onclickcapture={(event: MouseEvent) => {
    tell(event);
    holdPress(event);
  }}
  {@attach keepFocus(".add-key", ".console .key:not([aria-disabled=true])")}
>
  <Display />
  <Key blocked={ready.why} icon="add" label="Add files" legend="Add" onclick={() => pickFiles()} />
  {#if wide.current}
    <ToolbarGroup aria-label="Pages" class="key-group">
      {#each PAGE_ACTIONS as action (action.id)}
        {@render key(action)}
      {/each}
      {@render move()}
    </ToolbarGroup>
    <ToolbarGroup aria-label="History" class="key-group">
      {@render key(UNDO)}
      {@render key(REDO)}
    </ToolbarGroup>
    {@render key(DOWNLOAD)}
    {#each GROUPS as { keys, title } (title)}
      <ToolbarGroup aria-label={title} class="key-group tool-keys">
        {#each keys as each (each.id)}
          {#if "surface" in each}
            {@render toolKey(each)}
          {:else}
            {@render key(each)}
          {/if}
        {/each}
      </ToolbarGroup>
    {/each}
    <LaterMenu>
      <Key hint="Tools that are not implemented yet" icon="planned" label="Later" legend="Later">
        {#snippet trigger(props, face)}
          <MenuTrigger {...props}>{@render face()}</MenuTrigger>
        {/snippet}
      </Key>
    </LaterMenu>
  {:else}
    {#if picked && !working}
      {@render move()}
      {@render key(ROTATE, "Rotate")}
      {@render key(DELETE)}
    {:else}
      {#if merges}
        {@render key(MERGE)}
      {:else}
        {#each split as tool (tool.id)}
          {@render toolKey(tool)}
        {/each}
      {/if}
      {@render key(DOWNLOAD)}
    {/if}
    {@render key(UNDO)}
    <More />
  {/if}
</Toolbar>
<Panels bind:open={panelOpen} />
