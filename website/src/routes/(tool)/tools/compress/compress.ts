import type { SaveOptions } from "starlightpdf";
import { assemble, build, remade } from "../../desk/build.ts";
import { bytesOf, type DeskFile, pristine } from "../../desk/file.ts";
import type { Job } from "../../job.svelte.ts";
import { renderPage } from "../../library.ts";
import { eachFile, type Failure, isCancelled } from "../in-file.ts";

/** What a file may have at most of its bytes to be smaller: less is not worth another copy of its images. */
const GAIN = 0.99;
/** The pixels of the longer side of a page looked at for colour. */
const SIDE = 800;
/** The PDFs saved in gray, some of which keep a colour that the library does not convert. */
const grayed = new WeakSet<Blob>();

export interface Compressed {
  readonly failed: readonly Failure[];
  /** The files that would not get smaller, left alone. */
  readonly left: readonly DeskFile[];
  /** What takes the place of each file that changes. */
  readonly made: ReadonlyMap<DeskFile, DeskFile>;
}

/** Whether `image` has a pixel that is not gray. */
async function hasColour(image: Blob): Promise<boolean> {
  const bitmap = await createImageBitmap(image);
  const context = new OffscreenCanvas(bitmap.width, bitmap.height).getContext("2d", { willReadFrequently: true });
  if (!context) {
    return true;
  }
  context.drawImage(bitmap, 0, 0);
  const { data } = context.getImageData(0, 0, bitmap.width, bitmap.height);
  bitmap.close();
  for (let at = 0; at < data.length; at += 4) {
    if (data[at] !== data[at + 1] || data[at] !== data[at + 2]) {
      return true;
    }
  }
  return false;
}

/** Whether `file` is gray already, or as gray as the library makes it; its pages tell, as one gray saves as other bytes. */
async function isGray(file: DeskFile, job: Job): Promise<boolean> {
  const source = pristine(file);
  if (source && grayed.has(source.blob)) {
    return true;
  }
  const pdf = await assemble(file);
  try {
    for (let index = 0; index < file.pages.length; index += 1) {
      const going = { report: () => !job.signal.aborted };
      if (await hasColour(await renderPage(await pdf.page({ index }), { fit: SIDE }, going))) {
        return false;
      }
    }
    return true;
  } catch (error) {
    if (await isCancelled(error)) {
      throw error;
    }
    // A page that cannot be drawn may have colour.
    return false;
  } finally {
    await pdf.close();
  }
}

export async function compress(job: Job, files: readonly DeskFile[], options: SaveOptions): Promise<Compressed> {
  const left: DeskFile[] = [];
  const made = new Map<DeskFile, DeskFile>();
  const failed = await eachFile(files, async (file, index) => {
    job.step(index, files.length);
    const blob = await build(file, job, options);
    const known = bytesOf(file);
    const before = known ?? (await build(file, job)).size;
    if (blob.size <= before * GAIN || (options.colorSpace === "Gray" && !(await isGray(file, job)))) {
      // One compressed before keeps the size that it had first.
      if (options.colorSpace === "Gray") {
        grayed.add(blob);
      }
      const first = known === null ? before : (file.before ?? before);
      made.set(file, await remade(file, blob, first));
    } else {
      left.push(file);
    }
  });
  return { failed, left, made };
}
