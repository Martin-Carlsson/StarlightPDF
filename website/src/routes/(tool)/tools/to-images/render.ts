import { assemble } from "../../desk/build.ts";
import type { DeskFile, PageRef } from "../../desk/file.ts";
import type { Job } from "../../job.svelte.ts";
import { baseName, renderPage } from "../../library.ts";
import { eachFile, type Failure } from "../in-file.ts";
import { ownSide, type Scale } from "./size.ts";

const EXTENSIONS = { Jpeg: "jpg", Png: "png" };

export interface Settings extends Scale {
  readonly format: keyof typeof EXTENSIONS;
  /** 1 to 100, for JPEG. */
  readonly quality: number;
}

/** The name that the images of each of `files` start with: no two the same, not even but for case, as on some disks. */
function startsOf(files: readonly DeskFile[]): Map<DeskFile, string> {
  const taken = new Set<string>();
  return new Map(
    files.map((file) => {
      const base = baseName(file.name);
      let start = base;
      for (let number = 2; taken.has(start.toLowerCase()); number += 1) {
        start = `${base} (${number})`;
      }
      taken.add(start.toLowerCase());
      return [file, start];
    }),
  );
}

interface Images {
  readonly failed: readonly Failure[];
  readonly made: readonly { readonly blob: Blob; readonly name: string }[];
}

/** An image of each of `pages` that `files` have, with a name that ends in its page number; none of a file that fails. */
export async function toImages(
  job: Job,
  files: readonly DeskFile[],
  pages: ReadonlySet<PageRef>,
  { format, original, quality, resolution }: Settings,
): Promise<Images> {
  const images: { blob: Blob; name: string }[] = [];
  const starts = startsOf(files);
  let done = 0;
  const failed = await eachFile(
    files,
    async (file) => {
      const made: { blob: Blob; name: string }[] = [];
      const digits = String(file.pages.length).length;
      job.step(done, pages.size);
      const pdf = await assemble(file);
      try {
        for (const [index, page] of file.pages.entries()) {
          if (pages.has(page)) {
            job.step(done, pages.size);
            const fit = original ? ownSide(page) : null;
            const size = fit === null ? { resolution } : { fit };
            const blob = await renderPage(await pdf.page({ index }), { format, quality, ...size }, job);
            made.push({
              blob,
              name: `${starts.get(file)}-${String(index + 1).padStart(digits, "0")}.${EXTENSIONS[format]}`,
            });
            done += 1;
          }
        }
      } finally {
        await pdf.close();
      }
      images.push(...made);
    },
    "Try a lower resolution.",
  );
  return { failed, made: images };
}
