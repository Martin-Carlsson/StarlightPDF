import { TOOLS, type Tool } from "../tools.ts";
import { type Action, MERGE, UNLOCK, withoutFiles } from "./actions.ts";

interface Group {
  readonly keys: readonly (Action | Tool)[];
  /** What its keys are for. */
  readonly title: string;
}

function toolsOf(...ids: readonly string[]): Tool[] {
  return TOOLS.filter(({ id }) => ids.includes(id));
}

/** The keys that act on files, or on their selected pages, by what they are for. */
export const GROUPS: readonly Group[] = [
  {
    keys: [MERGE, ...toolsOf("split", "sheets", "resize", "compress", "to-images", "repair")],
    title: "Files",
  },
  { keys: toolsOf("watermark", "page-numbers", "comments", "redact", "fill-form"), title: "On the pages" },
  { keys: toolsOf("find", "metadata"), title: "Look up" },
  { keys: [...toolsOf("protect"), UNLOCK, ...toolsOf("signatures")], title: "Security" },
];

/** Why `tool` cannot be opened now; null if it can. */
export function whyNot(tool: Tool): string | null {
  return withoutFiles() ?? tool.blocked?.() ?? null;
}
