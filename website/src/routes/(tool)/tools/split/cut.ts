import { copyOf, type DeskFile, partOf } from "../../desk/file.ts";
import { baseName } from "../../library.ts";
import { wholeProblem } from "../../parts/whole.ts";
import { parseRanges, type Ranges } from "../../ranges.ts";

export interface Cut {
  /** The ids of the pages that a part starts at, for `selected`. */
  readonly before: ReadonlySet<string>;
  /** Pages per part, for `every`; maybe one that `wholeProblem` refuses while typed. */
  every: number | null;
  /** Parts, for `into`; as `every`. */
  into: number | null;
  mode: "every" | "into" | "ranges" | "selected";
  ranges: string;
}

/** The fewest parts to cut a file into. */
export const FEWEST = 2;

/** The page indexes of each part of a file. */
type Parts = readonly (readonly number[])[];

/** What a cut makes of some files. */
export interface Plan {
  readonly cuts: ReadonlyMap<DeskFile, Parts>;
  /** The files with too few pages for it. */
  readonly misfits: readonly DeskFile[];
  /** Why it cuts no file, if the cut is wrong for all of them. */
  readonly problem: string | null;
  /** The files it would leave in one piece. */
  readonly whole: readonly DeskFile[];
}

/** The parts of `pages` pages that start at each of `starts`, which are in order. */
function partsAt(starts: readonly number[], pages: number): Parts {
  return starts.map((start, part) => {
    const end = starts[part + 1] ?? pages;
    return Array.from({ length: end - start }, (_page, page) => start + page);
  });
}

/** The parts that `cut` makes of `file`, which `described` says more of in an error. */
function partsOf({ before, every, into, mode, ranges }: Cut, { pages }: DeskFile, described: string): Ranges {
  const { length } = pages;
  if (mode === "ranges") {
    return parseRanges(ranges, length, described);
  }
  if (mode === "selected") {
    const starts = [...pages.keys()].filter((index) => index === 0 || before.has(pages[index]?.id ?? ""));
    return { error: null, parts: partsAt(starts, length) };
  }
  const [number, least] = mode === "every" ? [every, 1] : [into, FEWEST];
  const problem = wholeProblem(number, least);
  if (number === null || problem !== undefined) {
    return { error: problem ?? "", parts: null };
  }
  if (mode === "every") {
    const starts = Array.from({ length: Math.ceil(length / number) }, (_, part) => part * number);
    return { error: null, parts: partsAt(starts, length) };
  }
  if (number > length) {
    return { error: `Enter at most ${length}, the pages${described || " there are"}`, parts: null };
  }
  // The first ones are longer by a page if it does not come out even.
  const starts = Array.from(
    { length: number },
    (_, part) => part * Math.floor(length / number) + Math.min(part, length % number),
  );
  return { error: null, parts: partsAt(starts, length) };
}

function isWhole([first, second]: Parts, { pages }: DeskFile): boolean {
  return second === undefined && first?.length === pages.length && first.every((page, index) => page === index);
}

export function planOf(cut: Cut, files: readonly DeskFile[]): Plan {
  const cuts = new Map<DeskFile, Parts>();
  const misfits: DeskFile[] = [];
  const whole: DeskFile[] = [];
  // What the longest file refuses, all do.
  let longest = 0;
  let problem: string | null = null;
  for (const file of files) {
    const { error, parts } = partsOf(cut, file, files.length > 1 ? ` of ${file.name}, the longest file` : "");
    if (file.pages.length > longest) {
      longest = file.pages.length;
      problem = error;
    }
    if (parts === null) {
      misfits.push(file);
    } else if (isWhole(parts, file)) {
      whole.push(file);
    } else {
      cuts.set(file, parts);
    }
  }
  return { cuts, misfits: problem === null ? misfits : [], problem, whole };
}

/** Which parts start at each page, by its id. */
export function marksOf({ cuts }: Plan): Map<string, string> {
  const marks = new Map<string, string>();
  for (const [{ pages }, parts] of cuts) {
    for (const [index, found] of Map.groupBy(parts.keys(), (part) => parts[part]?.[0] ?? 0)) {
      const numbers = found.map((part) => part + 1).join(", ");
      marks.set(pages[index]?.id ?? "", `${found.length === 1 ? "File" : "Files"} ${numbers}`);
    }
  }
  return marks;
}

/** The pages of the files cut that are in no part, by their ids. */
export function leftOutOf({ cuts }: Plan): Set<string> {
  return new Set(
    [...cuts].flatMap(([{ pages }, parts]) => {
      const used = new Set(parts.flat());
      return pages.filter((_page, index) => !used.has(index)).map(({ id }) => id);
    }),
  );
}

/** The files that take the place of each one cut; a page of several is another in each, with its bookmarks. */
export function split({ cuts }: Plan): Map<DeskFile, DeskFile[]> {
  return new Map(
    [...cuts].map(([file, parts]) => {
      const used = new Set<number>();
      const digits = String(parts.length).length;
      return [
        file,
        parts.map((part, index) => {
          const pages = part.flatMap((page) => file.pages[page] ?? []);
          const made = partOf(file, pages, `${baseName(file.name)}-${String(index + 1).padStart(digits, "0")}.pdf`);
          const own = part.every((page) => !used.has(page));
          for (const page of part) {
            used.add(page);
          }
          return own ? made : copyOf(made);
        }),
      ];
    }),
  );
}
