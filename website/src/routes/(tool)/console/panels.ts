import { createPopoverController } from "@ui-sdk/svelte/popover";
import { openEditor } from "../editor/open.ts";
import type { PanelTool, Tool } from "../tools.ts";

const FIELD = "input:not([type=hidden], [tabindex='-1']), button:not([tabindex='-1'])";
const TYPED = "input:not([type=range], [type=radio], [type=checkbox])";

/** The popover of console/Panels.svelte; its payload is the tool shown. */
export const popover = createPopoverController<PanelTool>();

/** Whether the panel opened last has yet to take the focus. */
let fresh = false;

/** Opens `tool`: its panel beside `anchor`, or the page editor. */
export function openTool(tool: Tool, anchor: HTMLElement): void {
  if (tool.surface === "editor") {
    openEditor("redact");
  } else {
    popover.open({ anchor, payload: tool });
  }
}

/** The next element with `startHere` takes the focus. */
export function awaitStart(): void {
  fresh = true;
}

/** An attachment: focuses the first field in `root` if its panel has just opened. */
export function startHere(root: HTMLElement): void {
  const field = root.querySelector<HTMLElement>(FIELD);
  if (!(fresh && field)) {
    return;
  }
  fresh = false;
  // The user went on to the pages while it loaded.
  if (document.activeElement?.closest("main, [role=dialog]")?.matches("main")) {
    return;
  }
  // On a touch screen a keyboard would cover it.
  if (field.matches(TYPED) && matchMedia("(pointer: coarse)").matches) {
    root.closest<HTMLElement>("[role=dialog]")?.focus();
    return;
  }
  field.focus();
  if (field instanceof HTMLInputElement && field.matches(TYPED)) {
    field.select();
  }
}
