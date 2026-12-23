import type { IconName } from "./parts/icons.ts";

export interface Tool {
  readonly hint: string;
  readonly icon: IconName;
  /** Its URL hash. */
  readonly id: string;
  readonly label: string;
  /** Its panel, which takes no props. */
  readonly load: () => Promise<{ readonly default: import("svelte").Component }>;
  /** The panel shows only while there is an input of this kind. */
  readonly needs: "image" | "pdf";
}

export const ORGANIZE: Tool = {
  hint: "Reorder, rotate, duplicate and delete pages, then merge or extract them.",
  icon: "organize",
  id: "organize",
  label: "Organize",
  load: async () => await import("./tools/organize/Panel.svelte"),
  needs: "pdf",
};

export const TOOLS: readonly Tool[] = [
  ORGANIZE,
  {
    hint: "Cut a PDF into several.",
    icon: "split",
    id: "split",
    label: "Split",
    load: async () => await import("./tools/split/Panel.svelte"),
    needs: "pdf",
  },
  {
    hint: "Make a PDF smaller.",
    icon: "compress",
    id: "compress",
    label: "Compress",
    load: async () => await import("./tools/compress/Panel.svelte"),
    needs: "pdf",
  },
  {
    hint: "Remove a PDF's password.",
    icon: "unlock",
    id: "unlock",
    label: "Unlock",
    load: async () => await import("./tools/unlock/Panel.svelte"),
    needs: "pdf",
  },
  {
    hint: "Save pages as PNG or JPEG.",
    icon: "to-images",
    id: "to-images",
    label: "PDF to images",
    load: async () => await import("./tools/to-images/Panel.svelte"),
    needs: "pdf",
  },
  {
    hint: "Make a PDF of JPEGs and PNGs.",
    icon: "from-images",
    id: "from-images",
    label: "Images to PDF",
    load: async () => await import("./tools/from-images/Panel.svelte"),
    needs: "image",
  },
  {
    hint: "Remove what is under the boxes you draw.",
    icon: "redact",
    id: "redact",
    label: "Redact",
    load: async () => await import("./tools/redact/Panel.svelte"),
    needs: "pdf",
  },
  {
    hint: "Edit a PDF's title, author and bookmarks.",
    icon: "metadata",
    id: "metadata",
    label: "Metadata",
    load: async () => await import("./tools/metadata/Panel.svelte"),
    needs: "pdf",
  },
  {
    hint: "Open a damaged PDF and save a clean copy.",
    icon: "repair",
    id: "repair",
    label: "Repair",
    load: async () => await import("./tools/repair/Panel.svelte"),
    needs: "pdf",
  },
];

/** Tools the library cannot do yet. */
export const PLANNED: readonly Pick<Tool, "icon" | "id" | "label">[] = [
  { icon: "lock", id: "protect", label: "Add password" },
  { icon: "watermark", id: "watermark", label: "Watermark, page numbers" },
  { icon: "forms", id: "forms", label: "Forms, signatures" },
  { icon: "text", id: "text", label: "Text, search, OCR" },
  { icon: "crop", id: "crop", label: "Crop, resize, N-up" },
  { icon: "annotations", id: "annotations", label: "Annotations" },
  { icon: "convert", id: "convert", label: "Convert" },
];
