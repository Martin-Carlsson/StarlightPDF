import { formatShortcut } from "@ui-sdk/svelte/shortcuts";

/** Of the sets of keys in `shortcut` the one to show: Macs have Backspace alone where others have Delete too. */
export function shownKeys(shortcut: string | undefined): string | undefined {
  const [first, second] = shortcut?.split(" ") ?? [];
  return second === "backspace" && formatShortcut("mod+a").includes("⌘") ? second : first;
}
