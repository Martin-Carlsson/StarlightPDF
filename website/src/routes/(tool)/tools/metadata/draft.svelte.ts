import type { TreeItemData } from "@ui-sdk/svelte/tree";
import type { Bookmark, InfoDictionary } from "starlightpdf";
import type { PdfInput } from "../../inputs.svelte.ts";
import type { Job } from "../../job.svelte.ts";
import { openInput, saveDocument } from "../../library.ts";

const LINE_BREAKS = /[\r\n]/gu;
const NAMED = /^#nameddest=/u;
const PAGE = /^#page=(?<page>\d+)/u;

export const FIELDS = [
  { key: "title", label: "Title" },
  { key: "author", label: "Author" },
  { key: "subject", label: "Subject" },
  { key: "keywords", label: "Keywords" },
  { key: "creator", label: "Creator" },
  { key: "producer", label: "Producer" },
] as const satisfies readonly { readonly key: keyof InfoDictionary; readonly label: string }[];

type Fields = Record<(typeof FIELDS)[number]["key"], string>;

/** A bookmark of the file or one to add. */
export interface Entry extends TreeItemData {
  readonly children?: Entry[];
  /** Its page or address; empty for none. */
  readonly target: string;
}

interface Added {
  readonly page: number;
  readonly title: string;
}

/** How `target` reads: its page, the name of a destination, or its address. */
function targetName(target: string): string {
  const { page } = PAGE.exec(target)?.groups ?? {};
  return page === undefined ? target.replace(NAMED, "") : `Page ${page}`;
}

/** The entries of `bookmarks`; adds those shown open to `open`. */
async function read(bookmarks: AsyncIterable<Bookmark>, open: string[], path = "file"): Promise<Entry[]> {
  const entries: Entry[] = [];
  for await (const bookmark of bookmarks) {
    const value = `${path}.${entries.length}`;
    const info = await bookmark.info();
    if (info.open) {
      open.push(value);
    }
    const children = await read(bookmark.children(), open, value);
    entries.push({
      label: info.title || "Untitled",
      target: targetName(info.target),
      value,
      ...(children.length > 0 && { children }),
    });
  }
  return entries;
}

/** `text` as a one-line input holds it, so that showing it is no change. */
function oneLine(text: string): string {
  return text.replace(LINE_BREAKS, "");
}

/** The user's changes to a file's metadata. */
export class Draft {
  added: readonly Added[] = $state.raw([]);
  readonly fields: Fields;
  readonly open: string[];
  readonly pages: number;
  readonly #bookmarks: readonly Entry[];
  readonly #before: Readonly<Fields>;

  constructor(info: Readonly<Fields>, bookmarks: readonly Entry[], open: string[], pages: number) {
    this.#before = {
      author: oneLine(info.author),
      creator: oneLine(info.creator),
      keywords: oneLine(info.keywords),
      producer: oneLine(info.producer),
      subject: oneLine(info.subject),
      title: oneLine(info.title),
    };
    this.#bookmarks = bookmarks;
    const fields = $state({ ...this.#before });
    this.fields = fields;
    this.open = open;
    this.pages = pages;
  }

  /** The file's bookmarks, then the added ones. */
  get entries(): Entry[] {
    const added = this.added.map(({ page, title }, index) => ({
      label: title,
      target: `Page ${page}, new`,
      value: `new.${index}`,
    }));
    return [...this.#bookmarks, ...added];
  }

  /** The fields the user changed, so the others keep their bytes. */
  get changes(): Partial<Fields> {
    return Object.fromEntries(
      FIELDS.filter(({ key }) => this.fields[key] !== this.#before[key]).map(({ key }) => [key, this.fields[key]]),
    );
  }
}

export async function readDraft(input: PdfInput): Promise<Draft> {
  const pdf = await openInput(input);
  try {
    const open: string[] = [];
    const bookmarks = await read(pdf.bookmarks(), open);
    return new Draft(await pdf.infoDictionary(), bookmarks, open, await pdf.pageCount());
  } finally {
    await pdf.close();
  }
}

/** `input` with the changes of `draft`. */
export async function apply(job: Job, input: PdfInput, draft: Draft): Promise<Blob> {
  const pdf = await openInput(input);
  try {
    await pdf.setInfoDictionary(draft.changes);
    for (const { page, title } of draft.added) {
      await pdf.addBookmark(null, { target: `#page=${page}`, title });
    }
    return await saveDocument(job, pdf);
  } finally {
    await pdf.close();
  }
}
