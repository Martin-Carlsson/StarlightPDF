import { registerShortcut } from "@ui-sdk/core/shortcuts";
import { desk } from "../desk/desk.svelte.ts";
import { type Action, PAGE_ACTIONS, REDO, UNDO, withoutFiles } from "./actions.ts";
import { paste } from "./clipboard.ts";
import { canFind, openFind } from "./panels.ts";

// Every shortcut of the page, as data, for the keyboard and for the list of them (Shortcuts.svelte).

interface Shortcut {
  /** UI SDK's names of the keys; several sets with a space between. */
  readonly keys: string;
  readonly label: string;
  /** Not there if the strips of pages have it (desk/strips.ts), or it is the browser's own (`paste`). */
  readonly run?: () => unknown;
  /** Whether it runs again while the keys are held. */
  readonly repeat?: boolean;
  /** Whether it can run now. */
  readonly when?: () => boolean;
}

/** What takes keys of its own while open: menus and the lists of selects, which take typing. */
const LISTS = "[role=menu], [role=listbox]:not([data-pages]), [role=combobox][aria-expanded=true]";

function outside(popups: string): boolean {
  return !document.activeElement?.closest(popups);
}

/** Whether keys are for the desk: panels have controls that use them too. */
function onDesk(): boolean {
  return outside(`${LISTS}, [role=dialog]`);
}

function withPages(): boolean {
  return desk.chosen.length > 0 && onDesk();
}

/** Whether the focus is among the pages or on nothing, where keys without a modifier act (WCAG 2.2, 2.1.4). */
function amongPages(): boolean {
  const { activeElement: focused, body } = document;
  return focused === null || focused === body || focused.closest("[data-pages]") !== null;
}

/** Whether to copy pages: text that is selected the browser copies. */
function canCopy(): boolean {
  return withPages() && `${getSelection() ?? ""}` === "";
}

function ofAction({ label, run, shortcut }: Action): Shortcut[] {
  if (shortcut === undefined) {
    return [];
  }
  const plain = !shortcut.includes("mod+");
  return [{ keys: shortcut, label, run, when: () => withPages() && (!plain || amongPages()) }];
}

function ofHistory({ label, run, shortcut = "" }: Action): Shortcut {
  return { keys: shortcut, label, repeat: true, run, when: () => outside(LISTS) };
}

/** By what they are for. */
export function shortcutsOf(list: () => void): { readonly shortcuts: readonly Shortcut[]; readonly title: string }[] {
  return [
    {
      shortcuts: [
        { keys: "arrowleft arrowright arrowup arrowdown", label: "Go to another page" },
        { keys: "space", label: "Select the page or not" },
        { keys: "shift+arrowleft shift+arrowright", label: "Select more pages" },
        {
          keys: "mod+a",
          label: "Select all",
          run: () => desk.selectAll(),
          when: () => !desk.empty && onDesk(),
        },
        { keys: "escape", label: "Clear the selection", run: () => desk.select([]), when: withPages },
      ],
      title: "Selecting",
    },
    {
      shortcuts: [
        { keys: "enter", label: "View the page" },
        ...PAGE_ACTIONS.flatMap(ofAction),
        { keys: "mod+c", label: "Copy", run: () => desk.copy(), when: canCopy },
        { keys: "mod+x", label: "Cut", run: () => desk.cut(), when: withPages },
        { keys: "mod+v", label: "Paste pages, images or PDFs" },
      ],
      title: "Pages",
    },
    {
      shortcuts: [
        ofHistory(UNDO),
        ofHistory(REDO),
        {
          keys: "mod+f",
          label: "Find text; again for the browser's own",
          run: openFind,
          when: () => withoutFiles() === null && canFind(),
        },
        { keys: "?", label: "Keyboard shortcuts", run: list, when: () => onDesk() && amongPages() },
      ],
      title: "Anywhere",
    },
  ];
}

/** Fields take what is pasted themselves. */
function whenPasted(event: ClipboardEvent): void {
  if (!event.defaultPrevented && onDesk() && outside("input, textarea, [contenteditable=true]")) {
    paste(event);
  }
}

/** Runs the page's shortcuts, but not while the user types, until the function given is called; `list` shows them. */
export function listen(list: () => void): () => void {
  const releases = shortcutsOf(list)
    .flatMap(({ shortcuts }) => shortcuts)
    .flatMap(({ keys, label, repeat = false, run, when }) =>
      run && when ? [registerShortcut(keys, () => run(), { description: label, repeat, when })] : [],
    );
  addEventListener("paste", whenPasted);
  return () => {
    removeEventListener("paste", whenPasted);
    for (const release of releases) {
      release();
    }
  };
}
