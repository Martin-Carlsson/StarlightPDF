import { desk } from "./desk/desk.svelte.ts";
import type { DeskFile } from "./desk/file.ts";
import { hasForm, whyNoForm } from "./editor/open.ts";
import type { Mode } from "./editor/session.svelte.ts";
import type { IconName } from "./parts/icons.ts";
import { detailed } from "./tools/metadata/scope.svelte.ts";
import { sheeted } from "./tools/sheets/scope.ts";
import { whyNot as withoutSignatures } from "./tools/signatures/scope.ts";

/** What the console gives a panel; it reads its targets from the desk (desk/desk.svelte.ts). */
export interface PanelProps {
  readonly close: () => void;
}

interface ToolKey {
  /** Why it cannot be used though there are files; null if it can. */
  readonly blocked?: () => string | null;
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
  /** Selects the fields whose text goes with its panel. */
  readonly keeps?: string;
  readonly load: () => Promise<{ readonly default: import("svelte").Component<PanelProps> }>;
  readonly surface: "popover";
}

/** A tool of the page editor (editor/). */
interface EditorTool extends ToolKey {
  /** What the editor starts with. */
  readonly mode: Mode;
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
  {
    icon: "watermark",
    id: "watermark",
    label: "Watermark",
    load: async () => await import("./tools/watermark/Panel.svelte"),
    surface: "popover",
    takes: "pages",
    title: "Watermark on",
  },
  {
    icon: "page-numbers",
    id: "page-numbers",
    label: "Page numbers",
    load: async () => await import("./tools/page-numbers/Panel.svelte"),
    surface: "popover",
    takes: "pages",
    title: "Page numbers on",
  },
  {
    icon: "annotations",
    id: "comments",
    label: "Comments",
    load: async () => await import("./tools/comments/Panel.svelte"),
    surface: "popover",
    takes: "pages",
    title: "Comments in",
  },
  {
    icon: "redact",
    id: "redact",
    label: "Redact",
    mode: "redact",
    surface: "editor",
    takes: "files",
    title: "Redact",
  },
  {
    blocked: whyNoForm,
    icon: "fields",
    id: "fill-form",
    label: "Fill form",
    mode: "forms",
    surface: "editor",
    takes: "files",
    targets: () => desk.targets.filter(hasForm),
    title: "Fill the form",
  },
  {
    icon: "find",
    id: "find",
    label: "Find",
    load: async () => await import("./tools/find/Panel.svelte"),
    surface: "popover",
    takes: "files",
    // Whatever is selected.
    targets: () => desk.open,
    title: "Find in",
  },
  {
    icon: "metadata",
    id: "metadata",
    // The title of a new bookmark.
    keeps: "form.stack [data-slot=input]",
    label: "Details",
    load: async () => await import("./tools/metadata/Panel.svelte"),
    surface: "popover",
    takes: "files",
    targets: detailed,
    title: "Details of",
  },
  {
    icon: "lock",
    id: "protect",
    keeps: "[data-slot=password-input-control]",
    label: "Protect",
    load: async () => await import("./tools/protect/Panel.svelte"),
    surface: "popover",
    takes: "files",
    title: "Protect",
  },
  {
    blocked: withoutSignatures,
    icon: "signatures",
    id: "signatures",
    label: "Signatures",
    load: async () => await import("./tools/signatures/Panel.svelte"),
    surface: "popover",
    takes: "files",
    title: "Signatures in",
  },
];

/** Tools the library cannot do yet. */
export const PLANNED: readonly Pick<Tool, "icon" | "id" | "label">[] = [
  { icon: "signatures", id: "sign", label: "Sign digitally" },
  { icon: "scan", id: "ocr", label: "OCR" },
  { icon: "convert", id: "convert", label: "Convert to other formats" },
];
