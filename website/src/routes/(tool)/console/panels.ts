import { createAlertDialogController } from "@ui-sdk/svelte/alert-dialog";
import { createPopoverController } from "@ui-sdk/svelte/popover";
import { openEditor } from "../editor/open.ts";
import { type PanelTool, TOOLS, type Tool } from "../tools.ts";

const FIELD = "input:not([type=hidden], [tabindex='-1']), button:not([tabindex='-1'])";
const TYPED = "input:not([type=range], [type=radio], [type=checkbox])";

/** The popover of console/Panels.svelte; its payload is the tool shown. */
export const popover = createPopoverController<PanelTool>();

/** Asks whether the panel of `from`, which has text that goes with it, may make place for that of `to`. */
export const leaving = createAlertDialogController<{ readonly from: PanelTool; readonly to: PanelTool }, "confirm">();

/** Whether the panel opened last has yet to take the focus. */
let fresh = false;
/** What had the focus when Find was opened by its shortcut. */
let from: Element | null = null;

/** The tool whose panel is open with text typed that goes with it, if not `to`; else null. */
function losing(to: Tool): PanelTool | null {
  const panel = document.querySelector<HTMLElement>(".panel[role=dialog]");
  const open = TOOLS.find(({ id }) => id === panel?.dataset["tool"]);
  if (!panel || open?.surface !== "popover" || open === to || open.keeps === undefined) {
    return null;
  }
  const fields = [...panel.querySelectorAll<HTMLInputElement>(open.keeps)];
  return fields.some(({ value }) => value !== "") ? open : null;
}

async function askToLeave(left: PanelTool, to: PanelTool): Promise<void> {
  const { returnValue } = await leaving.open({ payload: { from: left, to } });
  if (returnValue === "confirm") {
    popover.open({ payload: to });
  }
}

/** Opens `tool`: its panel (beside `keyOf`), or the page editor. Asks first if that loses what is typed in another. */
export function openTool(tool: Tool): void {
  if (tool.surface === "editor") {
    openEditor(tool.mode);
    return;
  }
  const left = losing(tool);
  if (left) {
    askToLeave(left, tool);
  } else {
    popover.open({ payload: tool });
  }
}

/** Has a press on a key that would open a panel ask first, as `openTool` does. */
export function holdPress(event: MouseEvent): void {
  const key = event.target instanceof Element ? event.target.closest<HTMLElement>("[data-tool]") : null;
  const tool = TOOLS.find(({ id }) => id === key?.dataset["tool"]);
  const left = key?.ariaDisabled !== "true" && tool ? losing(tool) : null;
  if (left && tool) {
    event.preventDefault();
    event.stopPropagation();
    openTool(tool);
  }
}

/** Whether the focus is where the keyboard is for the tool, but not in Find or where text goes, which keep the browser's own. */
export function canFind(): boolean {
  const focused = document.activeElement;
  return (
    Boolean(focused?.closest(".tool main, .console, .panel")) &&
    !focused?.matches(`${TYPED}, textarea, [data-tool="find"][role=dialog] *, [data-tool="find"][role=dialog]`)
  );
}

/** Selects the key of the tool `id`, or More where that is in its drawer. */
export function keyOf(id: string): string {
  return `.console [data-tool="${id}"], .console[data-layout="dock"] > .key:last-of-type`;
}

/** Opens Find with its field focused. */
export function openFind(): void {
  const tool = TOOLS.find(({ id }) => id === "find");
  const field = document.querySelector<HTMLInputElement>('[data-tool="find"][role=dialog] input');
  if (field) {
    field.focus();
    field.select();
  } else if (tool) {
    from = document.activeElement;
    openTool(tool);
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
  const stays = from !== null && document.activeElement === from;
  from = null;
  if (!stays && document.activeElement?.closest("main, [role=dialog]")?.matches("main")) {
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
