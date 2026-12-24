// The text of what the keys act on, as a file or on the clipboard.
import { desk } from "../../desk/desk.svelte.ts";
import type { DeskFile, PageRef } from "../../desk/file.ts";
import { counted } from "../../desk/names.ts";
import type { Job } from "../../job.svelte.ts";
import { baseName, plainly } from "../../library.ts";
import { listed, without } from "../../parts/text.ts";
import { finder } from "./finder.svelte.ts";
import { hasUnknown } from "./text.ts";

interface Texts {
  /** The names of the files that some text could not be read of, or that have none. */
  readonly lacking: readonly string[];
  /** The names of the files with characters that cannot be read. */
  readonly odd: readonly string[];
  readonly texts: readonly { readonly name: string; readonly text: string }[];
}

/** The text of the pages, a line each, with an empty one between two pages; null if one cannot be read. */
function joined(pages: readonly PageRef[]): string | null {
  const texts = pages.map((page) => finder.textOf(page));
  const text = texts.flatMap((one) => (one !== null && typeof one !== "string" && one.raw !== "" ? [one.raw] : []));
  return texts.some((one) => typeof one === "string") && text.length === 0 ? null : text.join("\n\n");
}

/** The text of the pages the keys act on, by file; throws if there is none. */
async function gather(job: Job): Promise<Texts> {
  const { selection, targetPages, targets } = desk;
  const all = selection.size === 0;
  const work = targets.map((file: DeskFile) => ({
    file,
    pages: file.pages.filter(({ id }) => all || selection.has(id)),
  }));
  await finder.readPages(job, targetPages);
  job.goOn();
  const read = work.map(({ file: { name }, pages }) => {
    const texts = pages.map((page) => finder.textOf(page));
    return {
      name,
      odd: texts.some((text) => text !== null && typeof text !== "string" && hasUnknown(text)),
      partly: texts.some((text) => typeof text === "string" || (text !== null && text.lost !== null)),
      text: joined(pages) ?? "",
    };
  });
  const texts = read.filter(({ text }) => text !== "");
  if (texts.length === 0) {
    throw new Error("The pages have no text that can be read. Pages that are images, as scans are, have none");
  }
  return {
    lacking: read.filter(({ partly, text }) => partly || text === "").map(({ name }) => name),
    odd: texts.filter(({ odd }) => odd).map(({ name }) => name),
    texts,
  };
}

function said(note: string, { lacking, odd }: Texts): string {
  const told = without(note, lacking.length === 0 ? [] : [`all text of ${listed(lacking)}`]);
  return odd.length === 0 ? told : `${told}, with unreadable characters in ${listed(odd)}`;
}

/** Downloads the text of each file as one of its own. */
export async function saveText(): Promise<void> {
  await desk.run("Saving text", async (job) => {
    const all = await gather(job);
    await desk.save(
      all.texts.map(({ name, text }) => ({
        blob: new Blob([text, "\n"], { type: "text/plain" }),
        name: `${baseName(name)}.txt`,
      })),
      job,
      "text.zip",
      said("", all),
    );
  });
}

/** Writes `text` to the clipboard; gives why the browser refuses, null if it does not. */
async function refusalOf(text: Promise<Blob>): Promise<string | null> {
  try {
    await navigator.clipboard.write([new ClipboardItem({ "text/plain": text })]);
    return null;
  } catch (error) {
    return plainly(error);
  }
}

export async function copyText(): Promise<void> {
  if (desk.job !== null) {
    return;
  }
  const text = Promise.withResolvers<Blob>();
  // Asked for at once, as a browser lets a page write only just after a press.
  const refusal = refusalOf(text.promise);
  // Refused, nothing waits for it.
  text.promise.catch(() => undefined);
  await desk.run("Copying text", async (job) => {
    try {
      const all = await gather(job);
      text.resolve(new Blob([all.texts.map((one) => one.text).join("\n\n")], { type: "text/plain" }));
      const why = await refusal;
      if (why !== null) {
        throw new Error(`The browser did not take it: ${why}`);
      }
      job.made();
      desk.note = said(`Text of ${counted(all.texts.length, "file")} copied`, all);
    } catch (error) {
      text.reject(error);
      throw error;
    }
  });
}
