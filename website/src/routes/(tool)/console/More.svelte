<script lang="ts">
import { Button } from "@ui-sdk/svelte/button";
import {
  createDrawerController,
  Drawer,
  DrawerBackdrop,
  DrawerClose,
  DrawerContent,
  DrawerTitle,
} from "@ui-sdk/svelte/drawer";
import { MenuTrigger } from "@ui-sdk/svelte/menu";
import { desk } from "../desk/desk.svelte.ts";
import Icon from "../parts/Icon.svelte";
import Scroll from "../parts/Scroll.svelte";
import Tip from "../parts/Tip.svelte";
import { PLANNED, TOOLS, type Tool } from "../tools.ts";
import {
  type Action,
  CLIPBOARD_ACTIONS,
  DOWNLOAD,
  MERGE,
  PAGE_ACTIONS,
  PASTE,
  REDO,
  UNLOCK,
  withoutFiles,
  withoutPages,
} from "./actions.ts";
import Key from "./Key.svelte";
import MoveMenu from "./MoveMenu.svelte";
import { openTool } from "./panels.ts";

const drawer = createDrawerController();
let more: HTMLElement | undefined;

/** Closes the drawer, then runs what its key does. */
function run(action: Action["run"]): void {
  drawer.close();
  action();
}

function open(tool: Tool): void {
  drawer.close();
  if (more) {
    openTool(tool, more);
  }
}
</script>

{#snippet key({ blocked, icon, label, run: act }: Pick<Action, "blocked" | "icon" | "label" | "run">, told = true)}
  {const why = $derived(blocked())}
  <Button
    class="more-key"
    aria-label={label}
    aria-description={why}
    disabled={why !== null}
    focusableWhenDisabled
    onclick={() => run(act)}
  >
    <Icon name={icon} />
    <span>
      {label}
      {#if told && why !== null}
        <span class="more-why">{why}</span>
      {/if}
    </span>
  </Button>
{/snippet}

<Key
  icon="more"
  label="More"
  legend="More"
  onclick={({ currentTarget }) => {
    more = currentTarget as HTMLElement;
    drawer.open();
  }}
/>
<Drawer controller={drawer}>
  <DrawerBackdrop />
  <DrawerContent class="more">
    <header class="panel-header">
      <DrawerTitle>All keys</DrawerTitle>
      <Tip label="Close">
        {#snippet trigger(props: Record<string, unknown>)}
          <DrawerClose {...props}><Icon name="close" /></DrawerClose>
        {/snippet}
      </Tip>
    </header>
    <Scroll>
      <h3 class="legend">{desk.chosen.length === 0 ? "Pages: select some first" : "Selected pages"}</h3>
      <div class="more-keys">
        {#each PAGE_ACTIONS as action (action.id)}
          {@render key(action, false)}
        {/each}
        {#each CLIPBOARD_ACTIONS as action (action.id)}
          {@render key(action, action === PASTE)}
        {/each}
        <MoveMenu onMove={() => drawer.close()}>
          <MenuTrigger
            class="more-key"
            aria-description={withoutPages()}
            disabled={withoutPages() !== null}
            focusableWhenDisabled
          >
            <Icon name="move" />
            Move to
          </MenuTrigger>
        </MoveMenu>
      </div>
      <h3 class="legend">Files</h3>
      <div class="more-keys">
        {@render key(MERGE)}
        {#each TOOLS as tool (tool.id)}
          {@render key({ blocked: withoutFiles, icon: tool.icon, label: tool.label, run: () => open(tool) })}
        {/each}
        {@render key(UNLOCK)}
        {@render key(DOWNLOAD)}
      </div>
      <h3 class="legend">Changes</h3>
      <div class="more-keys">
        {@render key(REDO)}
      </div>
      <h3 class="legend">Not implemented yet</h3>
      <div class="more-keys">
        {#each PLANNED as { icon, id, label } (id)}
          {@render key({ blocked: () => "Not implemented yet", icon, label, run: () => undefined }, false)}
        {/each}
      </div>
    </Scroll>
  </DrawerContent>
</Drawer>
