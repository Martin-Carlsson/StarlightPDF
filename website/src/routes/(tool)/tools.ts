import type { DeskFile } from "./desk/file.ts";
import type { IconName } from "./parts/icons.ts";
import { detailed } from "./tools/metadata/scope.svelte.ts";
import { sheeted } from "./tools/sheets/scope.ts";

/** What the console gives a panel; it reads its targets from the desk (desk/desk.svelte.ts). */
export interface PanelProps {
  readonly close: () => void;
}

interface ToolKey {
  readonly icon: IconName;
  readonly id: string;
  readonly label: string;
  /** Whether it acts on the selected pages, or on their files whole. */
  readonly takes: "files" | "pages";
  /** The files it acts on, if not all that the keys do. */
  readonly targets?: () => readonly DeskFile[];
  /** The start of its panel's heading, before what it acts on. */
  readonly title: string;
}

/** A tool with a panel, in a popover beside its key. */
export interface PanelTool extends ToolKey {
  readonly load: () => Promise<{ readonly default: import("svelte").Component<PanelProps> }>;
  readonly surface: "popover";
}

/** A tool of the page editor (editor/). */
interface EditorTool extends ToolKey {
  readonly surface: "editor";
}

export type Tool = EditorTool | PanelTool;

/** The tools with a key of their own, in the order of their keys. */
export const TOOLS: readonly Tool[] = [
  {
    icon: "split",
    id: "split",
    label: "Split",
    load: async () => await import("./tools/split/Panel.svelte"),
    surface: "popover",
    takes: "files",
    title: "Split",
  },
  {
    icon: "sheets",
    id: "sheets",
    label: "Pages per sheet",
    load: async () => await import("./tools/sheets/Panel.svelte"),
    surface: "popover",
    takes: "pages",
    targets: sheeted,
    // As those who know it search for it.
    title: "Pages per sheet (N-up):",
  },
  {
    icon: "resize",
    id: "resize",
    label: "Resize",
    load: async () => await import("./tools/resize/Panel.svelte"),
    surface: "popover",
    takes: "pages",
    title: "Resize",
  },
  {
    icon: "compress",
    id: "compress",
    label: "Compress",
    load: async () => await import("./tools/compress/Panel.svelte"),
    surface: "popover",
    takes: "files",
    title: "Compress",
  },
  {
    icon: "redact",
    id: "redact",
    label: "Redact",
    surface: "editor",
    takes: "files",
    title: "Redact",
  },
  {
    icon: "metadata",
    id: "metadata",
    label: "Details",
    load: async () => await import("./tools/metadata/Panel.svelte"),
    surface: "popover",
    takes: "files",
    targets: detailed,
    title: "Details of",
  },
  {
    icon: "to-images",
    id: "to-images",
    label: "Images",
    load: async () => await import("./tools/to-images/Panel.svelte"),
    surface: "popover",
    takes: "pages",
    title: "Images of",
  },
  {
    icon: "repair",
    id: "repair",
    label: "Repair",
    load: async () => await import("./tools/repair/Panel.svelte"),
    surface: "popover",
    takes: "files",
    title: "Repair",
  },
];

/** Tools the library cannot do yet. */
export const PLANNED: readonly Pick<Tool, "icon" | "id" | "label">[] = [
  { icon: "lock", id: "protect", label: "Add password" },
  { icon: "watermark", id: "watermark", label: "Watermark, page numbers" },
  { icon: "forms", id: "forms", label: "Forms, signatures" },
  { icon: "text", id: "text", label: "Text, search, OCR" },
  { icon: "annotations", id: "annotations", label: "Annotations" },
  { icon: "convert", id: "convert", label: "Convert" },
];
