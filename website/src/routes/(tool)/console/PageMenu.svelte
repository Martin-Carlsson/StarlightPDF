<script lang="ts">
import { Menu, MenuContent, MenuSeparator } from "@ui-sdk/svelte/menu";
import { desk } from "../desk/desk.svelte.ts";
import { pageElement } from "../desk/focus.ts";
import { pageMenu } from "../desk/page-menu.ts";
import { shownKeys } from "../parts/keys.ts";
import MenuAction from "../parts/MenuAction.svelte";
import SubMenu from "../parts/SubMenu.svelte";
import {
  type Action,
  COPY,
  CUT,
  DELETE,
  DUPLICATE,
  EXTRACT,
  PASTE,
  ROTATE,
  ROTATE_LEFT,
  VIEW,
  withoutPages,
} from "./actions.ts";
import MoveItems from "./MoveItems.svelte";

// The menu of a page: for the selection if the page is in it, else for that page, which is selected then.
function choose(event: Event | undefined): void {
  const page = event?.target instanceof Element ? event.target.closest<HTMLElement>("[data-page]") : null;
  const id = page?.dataset["page"];
  if (id === undefined) {
    return;
  }
  desk.at = id;
  if (!desk.selection.has(id)) {
    desk.select([id]);
  }
}
</script>

{#snippet item({ blocked, icon, label, run, shortcut }: Action, name = label)}
  <MenuAction {icon} label={name} onSelect={run} shortcut={shownKeys(shortcut)} why={blocked()} />
{/snippet}

<Menu
  controller={pageMenu}
  presentation="auto"
  onOpenChange={(opened, { event }) => {
    if (opened) {
      choose(event);
    }
  }}
>
  <MenuContent class="page-menu" finalFocus={() => pageElement(desk.at)}>
    {@render item(VIEW, "Open")}
    {@render item(ROTATE_LEFT)}
    {@render item(ROTATE)}
    {@render item(DUPLICATE)}
    <MenuSeparator />
    {@render item(CUT)}
    {@render item(COPY)}
    {@render item(PASTE)}
    <MenuSeparator />
    {@render item(DELETE)}
    {@render item(EXTRACT, "Extract")}
    <SubMenu icon="move" label="Move to" why={withoutPages()}><MoveItems /></SubMenu>
  </MenuContent>
</Menu>
