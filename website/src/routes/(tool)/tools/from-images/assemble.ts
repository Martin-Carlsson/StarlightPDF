import type { ImageInput } from "../../inputs.svelte.ts";
import type { Job } from "../../job.svelte.ts";
import { loadLibrary, type Size, saveDocument } from "../../library.ts";

/** Points per millimetre. */
const MM = 72 / 25.4;
/** The longest side of a page in points that common viewers take (ISO 32000-1:2008, Annex C.2). */
const LONGEST = 14_400;
/** Upright, in points: ISO 216 A4 and US Letter. */
const PAPERS = { a4: { height: 297 * MM, width: 210 * MM }, letter: { height: 792, width: 612 } };

export interface Layout {
  /** In millimetres. */
  readonly margin: number;
  /** `fit`: as large as the image. */
  readonly paper: keyof typeof PAPERS | "fit";
}

/** The size in pixels, as its orientation shows it. */
async function sizeOf({ file, name }: ImageInput): Promise<Size> {
  try {
    const image = await createImageBitmap(file);
    const { height, width } = image;
    image.close();
    return { height, width };
  } catch (error) {
    throw new Error(`${name} is not an image this browser reads`, { cause: error });
  }
}

/** The page for `image`, turned as it is, and the box in its middle that the image fills. */
function place(image: Size, { margin, paper }: Layout): { box: Size & { x: number; y: number }; page: Size } {
  const around = 2 * margin * MM;
  const longest = Math.max(image.width, image.height);
  let page: Size;
  if (paper === "fit") {
    const scale = Math.min(1, (LONGEST - around) / longest);
    page = { height: image.height * scale + around, width: image.width * scale + around };
  } else {
    const { height, width } = PAPERS[paper];
    page = image.width > image.height ? { height: width, width: height } : { height, width };
  }
  const scale = Math.min((page.width - around) / image.width, (page.height - around) / image.height);
  const [height, width] = [image.height * scale, image.width * scale];
  return { box: { height, width, x: (page.width - width) / 2, y: (page.height - height) / 2 }, page };
}

/** One PDF with a page for each of `images`. */
export async function assemble(job: Job, images: readonly ImageInput[], layout: Layout): Promise<Blob> {
  const { Document, Source } = await loadLibrary();
  const pdf = await Document.create();
  try {
    for (const [done, image] of images.entries()) {
      job.step(done, images.length + 1);
      const { box, page } = place(await sizeOf(image), layout);
      const made = await pdf.insertBlankPage(page);
      await made.drawImage(await Source.fromBlob(image.file), null, null, box);
    }
    job.step(images.length, images.length + 1);
    return await saveDocument(job, pdf);
  } finally {
    await pdf.close();
  }
}
