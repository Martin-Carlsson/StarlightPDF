// What the console's keys do to pages, as data, for the bar, the drawer and the shortcuts.
import { desk } from "../desk/desk.svelte.ts";
import { type DeskFile, locked } from "../desk/file.ts";
import { counted } from "../desk/names.ts";
import { lookAt } from "../editor/open.ts";
import type { IconName } from "../parts/icons.ts";
import { ready } from "./ready.svelte.ts";
import { filesText } from "./target.ts";

export interface Action {
  /** Why it cannot run now; null if it can. */
  readonly blocked: () => string | null;
  /** What it would do, and to what. */
  readonly hint?: () => string;
  readonly icon: IconName;
  readonly id: string;
  /** Its accessible name; `legend` is part of it. */
  readonly label: string;
  /** Shown under its icon. */
  readonly legend: string;
  /** The longest `legend`, if it changes. */
  readonly longest?: string;
  readonly run: () => Promise<void> | void;
  /** One of several is shown (shortcuts.ts). */
  readonly shortcut?: string;
}

/** The files that need their password again. */
function shut(): readonly DeskFile[] {
  return desk.files.filter((file) => desk.whyShut(file) === "password");
}

/** Why files cannot be read, when a key needs them to be. */
function whyShut(): string | null {
  const file = shut()[0] ?? desk.files.find((other) => desk.whyShut(other) !== null);
  return file ? desk.refusal(file) : null;
}

export function withoutFiles(): string | null {
  if (ready.why !== null) {
    return ready.why;
  }
  if (desk.files.length === 0) {
    return "Add files first";
  }
  return desk.open.length > 0 ? null : whyShut();
}

export function withoutPages(): string | null {
  return withoutFiles() ?? (desk.chosen.length === 0 ? "Select pages first" : null);
}

function look(): void {
  const page = desk.chosen.find(({ id }) => id === desk.at) ?? desk.chosen[0];
  if (page) {
    lookAt(page.id);
  }
}

export const ROTATE: Action = {
  blocked: withoutPages,
  icon: "rotate-right",
  id: "rotate-right",
  label: "Rotate right",
  legend: "Rotate right",
  run: () => desk.turn(1),
  shortcut: "r",
};

export const DELETE: Action = {
  blocked: withoutPages,
  icon: "delete",
  id: "delete",
  label: "Delete",
  legend: "Delete",
  run: () => desk.remove(),
  shortcut: "delete backspace",
};

export const ROTATE_LEFT: Action = {
  blocked: withoutPages,
  icon: "rotate-left",
  id: "rotate-left",
  label: "Rotate left",
  legend: "Rotate left",
  run: () => desk.turn(-1),
  shortcut: "shift+r",
};

export const DUPLICATE: Action = {
  blocked: withoutPages,
  icon: "duplicate",
  id: "duplicate",
  label: "Duplicate",
  legend: "Duplicate",
  run: () => desk.duplicate(),
  shortcut: "mod+d",
};

export const EXTRACT: Action = {
  blocked: withoutPages,
  icon: "extract",
  id: "extract",
  label: "Extract to a new file",
  legend: "Extract",
  run: () => desk.extract(),
};

export const VIEW: Action = {
  blocked: withoutPages,
  icon: "eye",
  id: "view",
  label: "View",
  legend: "View",
  run: look,
};

/** They act on the selected pages. */
export const PAGE_ACTIONS: readonly Action[] = [ROTATE_LEFT, ROTATE, DUPLICATE, DELETE, EXTRACT, VIEW];

export const CUT: Action = {
  blocked: withoutPages,
  icon: "cut",
  id: "cut",
  label: "Cut",
  legend: "Cut",
  run: () => desk.cut(),
  shortcut: "mod+x",
};

export const COPY: Action = {
  blocked: withoutPages,
  icon: "copy",
  id: "copy",
  label: "Copy",
  legend: "Copy",
  run: () => desk.copy(),
  shortcut: "mod+c",
};

export const PASTE: Action = {
  blocked: () => (desk.canPaste ? null : "Copy pages first"),
  icon: "paste",
  id: "paste",
  label: "Paste",
  legend: "Paste",
  run: () => desk.paste(),
  shortcut: "mod+v",
};

/** The bar has no room for them; the drawer and the menu of a page do. */
export const CLIPBOARD_ACTIONS: readonly Action[] = [CUT, COPY, PASTE];

export const UNDO: Action = {
  blocked: () => (desk.canUndo ? null : "Nothing to undo"),
  hint: () => `Undo: ${desk.undoes}`,
  icon: "undo",
  id: "undo",
  label: "Undo",
  legend: "Undo",
  run: () => desk.undo(),
  shortcut: "mod+z",
};

export const REDO: Action = {
  blocked: () => (desk.canRedo ? null : "Nothing to redo"),
  hint: () => `Redo: ${desk.redoes}`,
  icon: "redo",
  id: "redo",
  label: "Redo",
  legend: "Redo",
  run: () => desk.redo(),
  shortcut: "mod+shift+z mod+y",
};

function whyNotMerge(): string | null {
  if (ready.why !== null) {
    return ready.why;
  }
  if (desk.targets.length > 1) {
    return null;
  }
  if (desk.files.length === 1) {
    return "Needs two files";
  }
  return withoutFiles() ?? (desk.open.length > 1 ? "Select pages of two files, or none" : whyShut());
}

export const MERGE: Action = {
  blocked: whyNotMerge,
  hint: () => {
    const { open, targets, without } = desk;
    // A copy is not `open`, so what is left out comes after what it goes into.
    return `Merge ${filesText([...targets])} into ${targets[0]?.name}${targets === open ? without : ""}`;
  },
  icon: "merge",
  id: "merge",
  label: "Merge",
  legend: "Merge",
  run: () => desk.merge(),
};

/** The files that Unlock would open; only with none left does it take passwords off. */
function toOpen(): readonly DeskFile[] {
  return desk.selected.length === 0 ? shut() : [];
}

function whyNotUnlock(): string | null {
  if (ready.why !== null) {
    return ready.why;
  }
  if (desk.canUnlock || toOpen().length > 0) {
    return null;
  }
  if (desk.files.length > 0 && !desk.files.some((file) => locked(file) || desk.whyShut(file) === "password")) {
    return "No file has a password";
  }
  return withoutFiles() ?? "The files selected have no password";
}

function passwordsOf(files: readonly DeskFile[]): string {
  return files.length === 1 ? `the password of ${files[0]?.name}` : `the passwords of ${counted(files.length, "file")}`;
}

async function unlock(): Promise<void> {
  const files = toOpen();
  if (files.length === 0) {
    desk.unlock();
  }
  for (const file of files) {
    await desk.reopen(file);
    if (desk.whyShut(file) !== null) {
      return;
    }
  }
}

export const UNLOCK: Action = {
  blocked: whyNotUnlock,
  hint: () => {
    const files = toOpen();
    return files.length > 0 ? `Enter ${passwordsOf(files)}` : `Remove ${passwordsOf(desk.targets.filter(locked))}`;
  },
  icon: "unlock",
  id: "unlock",
  label: "Unlock",
  legend: "Unlock",
  run: unlock,
};

/** What Download takes: the files selected whole, if that is all that is selected; else every file. */
function taken(): readonly DeskFile[] {
  const { chosen, open, targets } = desk;
  const whole = chosen.length > 0 && chosen.length === targets.reduce((sum, { pages }) => sum + pages.length, 0);
  return whole && targets.length < open.length ? targets : open;
}

export const DOWNLOAD: Action = {
  blocked: () => desk.busy ?? withoutFiles(),
  hint: () => `Download ${filesText(taken())}`,
  icon: "download",
  id: "download",
  get label() {
    const { length } = taken();
    if (length === desk.files.length || length === 0) {
      return length > 1 ? "Download all" : "Download";
    }
    return `Download ${counted(length, "file")}`;
  },
  get legend() {
    return this.label;
  },
  longest: "Download 88 files",
  run: async () => desk.download(taken()),
};
