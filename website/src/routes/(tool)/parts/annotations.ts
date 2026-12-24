import type { AnnotationKind } from "starlightpdf";

/** What each kind of annotation is called (ISO 32000-2:2020, Table 171). */
const NAMES: Partial<Readonly<Record<AnnotationKind, string>>> = {
  Ellipse: "Ellipse",
  FileAttachment: "Attached file",
  FreeText: "Text box",
  Highlight: "Highlight",
  Ink: "Drawing",
  Line: "Line",
  Link: "Link",
  Media: "Media",
  Model3d: "3D model",
  Note: "Note",
  Polygon: "Polygon",
  Polyline: "Connected lines",
  Rectangle: "Rectangle",
  RubberStamp: "Stamp",
  Squiggly: "Wavy underline",
  Strikeout: "Strike out",
  Underline: "Underline",
};
/** Of those the library has no kind for, by subtype. */
const OTHERS: ReadonlyMap<string, string> = new Map([
  ["Caret", "Inserted text"],
  ["Projection", "Projection"],
  ["Sound", "Sound"],
]);

/** What an annotation of `kind`, null if it cannot be read, is called; `subtype` is as the file has it, empty if unknown. */
export function annotationName(kind: AnnotationKind | null, subtype = ""): string {
  return OTHERS.get(subtype) ?? (kind && NAMES[kind]) ?? "Annotation";
}

/** `name` within a sentence. */
export function lowered(name: string): string {
  return `${name.charAt(0).toLowerCase()}${name.slice(1)}`;
}
