// Where files dropped or pasted go: images between pages, PDFs into files of their own or at the end of one.
import { desk, type Place } from "../desk/desk.svelte.ts";
import { type Drop, type Point, pageDrop, shutAt } from "../desk/drop.ts";
import { isImage } from "../desk/source.ts";

export const TYPES: ReadonlySet<string> = new Set(["application/pdf", "image/jpeg", "image/png"]);
export const WRONG = "Not a PDF, JPEG or PNG";

type PageDrop = Extract<Drop, { kind: "pages" }>;

interface Aim {
  /** The place among pages, if any of the files goes there. */
  readonly drop: PageDrop | null;
  /** Why none can go there; null if they can. */
  readonly refused: string | null;
  /** What would happen, as text. */
  readonly told: string;
}

/** Where files of `types` go if dropped at `point`. */
export function aimAt(point: Point, types: readonly string[]): Aim {
  const shut = desk.files.find(({ id }) => id === shutAt(point));
  const refused = shut ? desk.refusal(shut) : null;
  if (refused !== null) {
    return { drop: null, refused, told: refused };
  }
  const found = pageDrop(point);
  if (found?.kind !== "pages") {
    return { drop: null, refused, told: "Drop to add" };
  }
  const name = desk.files.find(({ id }) => id === found.place.file)?.name ?? "";
  if (found.end) {
    return { drop: found, refused, told: `Add to the end of ${name}` };
  }
  const images = types.filter((type) => type.startsWith("image/")).length;
  const own = types.length - images > 1 ? "new files" : "a new file";
  if (images === 0) {
    return { drop: null, refused, told: `Add as ${own}` };
  }
  return {
    drop: found,
    refused,
    told: images === types.length ? `Add to ${name}` : `Images to ${name}, PDFs as ${own}`,
  };
}

/** Adds `files` as one step: all at `place` if that is the `end` of a file, else only the images. */
export function takeIn(files: readonly File[], place?: Place, end = false): void {
  if (end) {
    desk.add(files, place);
    return;
  }
  const step = crypto.randomUUID();
  desk.add(
    files.filter((file) => !isImage(file)),
    undefined,
    step,
  );
  desk.add(files.filter(isImage), place, step);
}
