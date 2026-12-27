// What the editor reads from PDFs, and how it applies what was put on their pages.
import type { Annotation, AnnotationInfo, Document, Matrix, Page, Rect } from "starlightpdf";
import { build, optimizationsOf, remade, saveAdded, saveKept } from "../desk/build.ts";
import { type DeskFile, pristine, QUARTER, sizeOf, untouched } from "../desk/file.ts";
import { type ImageSource, openSource, type PdfSource, readImage } from "../desk/source.ts";
import type { Job } from "../job.svelte.ts";
import { loadLibrary } from "../library.ts";
import { inFile } from "../tools/in-file.ts";
import { type EditOf, isDrawn, pathOf, textOptions, unboxed } from "./edits.ts";
import { fill } from "./fields.ts";
import { boundsOf, hull, near, type Point, turnedBox } from "./geometry.ts";
import { addressOf } from "./links.ts";
import { amend, type NoteChange } from "./notes.ts";
import { retypeAll } from "./retype.ts";
import type { Listed } from "./session.svelte.ts";

/** How a JPEG (ISO/IEC 10918-1, B.1.1.3) and a PNG (ISO/IEC 15948:2004, 5.2) start. */
const STARTS: readonly (readonly number[])[] = [
  [0xff, 0xd8, 0xff],
  [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a],
];
const LONGEST_START = 8;
/** How many numbers a quadrilateral is. */
const QUAD = 8;

/** The quadrilaterals of a mark that cover something, as eight numbers each. */
function quadsOf({ quads }: AnnotationInfo): number[][] {
  const all = Array.from({ length: Math.floor(quads.length / QUAD) }, (_, index) =>
    quads.slice(QUAD * index, QUAD * (index + 1)),
  );
  return all.filter((quad) => outlineOf(quad).length > 2);
}

function outlineOf(quad: readonly number[]): readonly Point[] {
  return hull(
    Array.from({ length: quad.length / 2 }, (_, index) => ({ x: quad[2 * index] ?? 0, y: quad[2 * index + 1] ?? 0 })),
  );
}

/** What the mark covers: its quadrilaterals, else its rectangle (ISO 32000-2:2020, 12.5.6.23). */
function areasOf(mark: AnnotationInfo): readonly (readonly Point[])[] {
  const { height, width, x, y } = mark;
  const areas = quadsOf(mark).map(outlineOf);
  if (areas.length > 0) {
    return areas;
  }
  return [
    [
      { x, y },
      { x: x + width, y },
      { x: x + width, y: y + height },
      { x, y: y + height },
    ],
  ];
}

/** A redaction mark a PDF has, on its page as displayed. */
interface SourceMark {
  readonly areas: readonly (readonly Point[])[];
  /** The page's index. */
  readonly index: number;
  /** Its number on its page, from 1. */
  readonly number: number;
}

export interface SourceMarks {
  readonly marks: readonly SourceMark[];
  /** False if an annotation cannot be read, so that `marks` may lack some. */
  readonly whole: boolean;
}

async function markOf(annotation: Annotation): Promise<AnnotationInfo | "other" | "unreadable"> {
  const info = await annotation.info().catch(() => null);
  if (info === null) {
    return "unreadable";
  }
  return info.kind === "Redact" ? info : "other";
}

/** The redaction marks `source` has. */
export async function readMarks(source: PdfSource): Promise<SourceMarks> {
  const pdf = await openSource(source);
  try {
    const marks: SourceMark[] = [];
    let whole = true;
    const count = await pdf.pageCount();
    for (let index = 0; index < count; index += 1) {
      let number = 0;
      for await (const annotation of (await pdf.page({ index })).annotations()) {
        const found = await markOf(annotation);
        whole &&= found !== "unreadable";
        if (typeof found !== "string") {
          number += 1;
          marks.push({ areas: areasOf(found), index, number });
        }
      }
    }
    return { marks, whole };
  } finally {
    await pdf.close();
  }
}

/** The corners of `rect`, whichever way y goes. */
function cornersOf({ height, width, x, y }: Rect): Point[] {
  return [
    { x, y },
    { x: x + width, y: y + height },
  ];
}

/** Where a point of the page as displayed is in default user space. */
function toUser({ dx, dy, m11, m12, m21, m22 }: Matrix, { x, y }: Point): Point {
  return { x: m11 * x + m21 * y + dx, y: m12 * x + m22 * y + dy };
}

/** The other way. */
function fromUser({ dx, dy, m11, m12, m21, m22 }: Matrix, { x, y }: Point): Point {
  const by = m11 * m22 - m12 * m21;
  return { x: (m22 * (x - dx) - m21 * (y - dy)) / by, y: (m11 * (y - dy) - m12 * (x - dx)) / by };
}

/** What each page of `source` would show without its crop: its media box, in points from its top-left as displayed. */
export async function readSheets(source: PdfSource): Promise<Rect[]> {
  const pdf = await openSource(source);
  try {
    const sheets: Rect[] = [];
    const count = await pdf.pageCount();
    for (let index = 0; index < count; index += 1) {
      const page = await pdf.page({ index });
      const matrix = await page.userSpaceMatrix();
      const media = await page.boundary({ kind: "Media" });
      sheets.push(boundsOf(cornersOf(media).map((corner) => fromUser(matrix, corner))));
    }
    return sheets;
  } finally {
    await pdf.close();
  }
}

/** `file` as a PDF of its own, with all its changes. */
async function sourceOf(file: DeskFile, job: Job): Promise<PdfSource> {
  const source = untouched(file) ? pristine(file) : (await remade(file, await build(file, job))).origin;
  if (!source) {
    throw new Error("It has no pages");
  }
  return source;
}

/** The image in `file`, which is a JPEG or PNG. */
export async function readStamp(file: File): Promise<ImageSource> {
  const start = new Uint8Array(await file.slice(0, LONGEST_START).arrayBuffer());
  if (!STARTS.some((bytes) => bytes.every((byte, at) => start[at] === byte))) {
    throw new Error("It is not a JPEG or PNG");
  }
  return await readImage(file.name, file);
}

/** Takes the marks with these numbers off `page`; gives them, to put back. */
async function setAside(page: Page, numbers: ReadonlySet<number>): Promise<AnnotationInfo[]> {
  const found: { readonly annotation: Annotation; readonly info: AnnotationInfo }[] = [];
  for await (const annotation of page.annotations()) {
    const info = await markOf(annotation);
    if (typeof info !== "string") {
      found.push({ annotation, info });
    }
  }
  const aside = found.filter((_, index) => numbers.has(index + 1));
  for (const { annotation } of aside) {
    await annotation.delete();
  }
  return aside.map(({ info }) => info);
}

/** What goes from a page. */
export interface PageWork {
  readonly boxes: readonly Pick<Listed, "box">[];
  readonly index: number;
  /** The numbers of the marks it has that stay. */
  readonly left: ReadonlySet<number>;
}

/** Removes what is under the boxes of `work`, and under the marks its page has but for those left out. */
async function redact(job: Job, pdf: Document, { boxes, index, left }: PageWork): Promise<void> {
  const aside = left.size > 0 ? await setAside(await pdf.page({ index }), left) : [];
  const page = await pdf.page({ index });
  for (const { box } of boxes) {
    await page.addAnnotation(null, { ...box, color: "#000", kind: "Redact" });
  }
  await pdf.applyRedactions(job.report, { pages: [index] });
  for (const mark of aside) {
    const { author, color, contents, height, kind, opacity, width, x, y } = mark;
    // A quadrilateral without an area is refused, and so is all else a mark has, as a popup.
    const quads = quadsOf(mark).flat();
    await (await pdf.page({ index })).addAnnotation(null, {
      author,
      color,
      contents,
      height,
      kind,
      opacity,
      quads,
      width,
      x,
      y,
    });
  }
}

type ListedOf<K extends Listed["kind"]> = EditOf<K> & Listed;

/** Draws an image or a text on its page of `pdf`, which is displayed as when that was upright meanwhile. */
async function drawUpright(pdf: Document, edit: ListedOf<"image"> | ListedOf<"text">): Promise<void> {
  const { box, index, ref, turns } = edit;
  const { Source } = await loadLibrary();
  const page = await pdf.page({ index });
  if (turns > 0) {
    await page.rotateBy({ degrees: -turns * QUARTER });
  }
  const { height, width, x, y } = turnedBox(box, sizeOf(ref), -turns);
  if (edit.kind === "image") {
    await page.drawImage(await Source.fromBlob(edit.image.blob), null, null, { height, width, x, y });
  } else {
    await page.drawText(null, textOptions(edit, { width, x, y }));
  }
  if (turns > 0) {
    await page.rotateBy({ degrees: turns * QUARTER });
  }
}

/** Draws what an edit makes part of its page. */
async function draw(pdf: Document, edit: Listed): Promise<void> {
  if (edit.kind === "image" || edit.kind === "text") {
    await drawUpright(pdf, edit);
  } else if (edit.kind === "shape") {
    const { box, color, fill: inside, index, shape, turns, width } = edit;
    await (await pdf.page({ index })).drawPath(null, {
      path: pathOf(edit, box, turns),
      stroke: color,
      strokeWidth: width,
      ...(inside !== null && shape !== "line" && shape !== "pen" && { fill: inside }),
    });
  }
}

/** Puts the annotation that an edit is on its page. */
async function annotate(pdf: Document, edit: Listed): Promise<void> {
  const page = await pdf.page({ index: edit.index });
  const { height, width, x, y } = edit.box;
  if (edit.kind === "note") {
    await page.addAnnotation(null, { color: edit.color, contents: edit.text, kind: "Note", popup: true, x, y });
  } else if (edit.kind === "marking") {
    const { box, color, markup, quads, text, turns } = edit;
    const corners = quads.flatMap((quad) => unboxed(quad, box, turns)).flatMap((corner) => [corner.x, corner.y]);
    await page.addAnnotation(null, { color, contents: text, kind: markup, quads: corners });
  } else if (edit.kind === "link") {
    const { address, file, leads } = edit;
    const found =
      leads === null ? addressOf(address) : { target: `#page=${file.pages.findIndex(({ id }) => id === leads) + 1}` };
    if ("why" in found) {
      throw new Error(found.why);
    }
    await page.addAnnotation(null, { height, kind: "Link", target: found.target, width, x, y });
  }
}

/** Has the page of `edit` show only its box, which is where the media box is if it is that near. */
async function crop(pdf: Document, { box, index }: Listed): Promise<void> {
  const page = await pdf.page({ index });
  const matrix = await page.userSpaceMatrix();
  const [low, high] = cornersOf(await page.boundary({ kind: "Media" }));
  const wanted = boundsOf(cornersOf(box).map((corner) => toUser(matrix, corner)));
  const [from, to] = cornersOf(wanted).map((corner) => ({
    x: [low?.x, high?.x].find((side) => side !== undefined && near(side, corner.x)) ?? corner.x,
    y: [low?.y, high?.y].find((side) => side !== undefined && near(side, corner.y)) ?? corner.y,
  }));
  if (from && to) {
    await page.setBoundary(boundsOf([from, to]));
  }
}

/** What to do to a file. */
interface Work {
  /** Whether it only adds, after what was signed (adds.ts). */
  readonly adds?: boolean;
  readonly edits: readonly Listed[];
  /** What becomes of fields it has, by their numbers: their value, or null to delete them. */
  readonly fields?: ReadonlyMap<number, string | null>;
  readonly notes?: readonly NoteChange[];
  /** Told if something in the file may still keep the text of annotations that go. */
  readonly onTraced?: () => void;
  /** What goes, by page. */
  readonly redactions: readonly PageWork[];
}

/**
 * `file` with its annotations changed, its form filled, its text edited and what is drawn, then without what is redacted, that too, then
 * with what is marked, then cropped; two steps of `job`, from step `done` of `total`.
 */
export async function applied(
  job: Job,
  file: DeskFile,
  { adds = false, edits, fields = new Map(), notes = [], onTraced, redactions }: Work,
  [done, total]: readonly [done: number, total: number],
): Promise<DeskFile> {
  const { name } = file;
  job.step(done, total);
  const source = await inFile(name, async () => sourceOf(file, job));
  const pdf = await openSource(source);
  /** One at a time, so that an error can say which it is on. */
  async function each(found: readonly Listed[], put: (to: Document, edit: Listed) => Promise<void>): Promise<void> {
    for (const edit of found) {
      const what = edit.kind === "image" ? edit.image.name : edit.name.toLowerCase();
      await inFile(`${name}, page ${edit.index + 1}, ${what}`, async () => put(pdf, edit));
    }
  }
  try {
    // First, as a field that is deleted takes its annotations along, by whose numbers these go.
    if (notes.length > 0 && (await inFile(name, async () => amend(pdf, notes, job)))) {
      onTraced?.();
    }
    if (fields.size > 0) {
      await inFile(name, async () => fill(pdf, fields));
    }
    // Before what is redacted, as a mark is over what the page showed.
    const retypes = edits.filter((edit): edit is ListedOf<"retype"> => edit.kind === "retype");
    for (const [index, here] of Map.groupBy(retypes, (edit) => edit.index)) {
      const page = `${name}, page ${index + 1}`;
      const { refused } = await inFile(page, async () => retypeAll(pdf, index, here));
      for (const edit of here.filter(({ at }) => refused.has(at))) {
        await inFile(`${page}, ${edit.name.toLowerCase()}`, async () => Promise.reject(refused.get(edit.at)));
      }
    }
    await each(edits.filter(isDrawn), draw);
    for (const work of redactions) {
      await inFile(`${name}, page ${work.index + 1}`, async () => redact(job, pdf, work));
    }
    // After what is redacted, as that takes the annotations it meets along.
    await each(edits, annotate);
    // Last, as all others are placed on the page as it showed.
    for (const edit of edits.filter(({ kind }) => kind === "crop")) {
      await inFile(`${name}, page ${edit.index + 1}`, async () => crop(pdf, edit));
    }
    job.step(done + 1, total);
    const kept = new Set([...(source.optimizations ?? []), ...optimizationsOf(file)]);
    if (edits.some(({ kind }) => kind === "image")) {
      // PNG pixels are embedded uncompressed, and an image as often as it is drawn.
      kept.add("CompressStreams").add("Deduplicate");
    }
    return await inFile(name, async () =>
      remade(file, await (adds ? saveAdded(pdf, job) : saveKept(pdf, job, { optimizations: [...kept] }))),
    );
  } finally {
    await pdf.close();
  }
}
