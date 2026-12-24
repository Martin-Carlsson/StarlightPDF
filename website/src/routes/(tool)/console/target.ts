// What the keys act on, as text: for their tooltips, the headings of the panels and the display.
import { desk } from "../desk/desk.svelte.ts";
import type { DeskFile } from "../desk/file.ts";
import { counted } from "../desk/names.ts";
import type { Tool } from "../tools.ts";

/** `files`; `all` starts it if they are all of several. If they are all that can be read, it names the others. */
export function filesText(files: readonly DeskFile[] = desk.targets, all = "all "): string {
  const [first] = files;
  const without = files === desk.open ? desk.without : "";
  if (files.length === 1 && first) {
    return `${first.name}${without}`;
  }
  return `${files.length === desk.files.length ? all : ""}${counted(files.length, "file")}${without}`;
}

/** Whether the keys act on whole files. */
function isWhole(): boolean {
  const { chosen, targets } = desk;
  return chosen.length === 0 || chosen.length === targets.reduce((sum, { pages }) => sum + pages.length, 0);
}

/** The selected pages and their files, or those alone if nothing else is in them. */
export function pagesText(all?: string): string {
  const { chosen, targets } = desk;
  return isWhole() ? filesText(targets, all) : `${counted(chosen.length, "page")} in ${filesText(targets, "")}`;
}

/** What the display says that the keys act on. */
export function targetText(): string {
  const { chosen, files, open, pages } = desk;
  const [first] = files;
  if (!first) {
    return "No files";
  }
  if (open.length === 0) {
    const why = files.every((file) => desk.whyShut(file) === "password") ? "locked" : "not readable";
    return files.length === 1 ? `${first.name} is ${why}` : `${counted(files.length, "file")}, ${why}`;
  }
  // Not as with nothing selected, when the keys for pages do nothing.
  return chosen.length > 1 && chosen.length === pages.length
    ? `All ${counted(chosen.length, "page")} selected`
    : pagesText("All ");
}

/** What `tool` would do, and to what. */
export function titleOf({ label, surface, takes, targets, title }: Tool): string {
  if (desk.open.length === 0) {
    return `${label}: no files`;
  }
  if (surface === "editor") {
    // It opens on one page.
    const [page] = desk.targetPages;
    const file = targets ? targets()[0] : page && desk.fileWith(page.id);
    return file ? `${title} in ${file.name}` : label;
  }
  const paged = takes === "pages" && (desk.chosen.length > 0 || !targets);
  if (paged && !isWhole() && title.endsWith(" in")) {
    return `${title.slice(0, -" in".length)} on ${counted(desk.chosen.length, "page")} of ${filesText(desk.targets, "")}`;
  }
  return `${title} ${paged ? pagesText() : filesText(targets?.())}`;
}
