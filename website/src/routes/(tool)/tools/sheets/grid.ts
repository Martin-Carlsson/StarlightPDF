// How pages lie on sheets.
import type { Size } from "../../library.ts";
import { MM, type PaperName, paperSize } from "../../parts/papers.ts";
import { wholeProblem } from "../../parts/whole.ts";

/** The most cells across or down. */
export const MOST = 20;
/** The widest margin, in millimetres. */
export const WIDEST = 50;
/** Cells across and down, for pages that are upright; turned for those on their side. */
const GRIDS = { 16: [4, 4], 2: [2, 1], 4: [2, 2], 6: [3, 2], 9: [3, 3] } as const;

export type Preset = keyof typeof GRIDS;
export const PRESETS: readonly Preset[] = [2, 4, 6, 9, 16];

export interface Settings {
  /** Null while its field is empty, as the other numbers. */
  columns: number | null;
  /** In millimetres. */
  margin: number | null;
  /** `auto`: whichever shows the pages larger. */
  orientation: "auto" | "landscape" | "portrait";
  paper: PaperName;
  /** Null for `columns` by `rows`. */
  preset: Preset | null;
  rows: number | null;
}

export interface Layout {
  readonly columns: number;
  /** In points. */
  readonly margin: number;
  readonly rows: number;
  readonly sheet: Size;
}

/** What is wrong with the numbers of `settings`; null if nothing is. */
export function problemOf({ columns, margin, preset, rows }: Settings): string | null {
  if (preset === null && (wholeProblem(columns, 1, MOST) ?? wholeProblem(rows, 1, MOST)) !== undefined) {
    return "Correct the columns and rows first";
  }
  return wholeProblem(margin, 0, WIDEST) === undefined ? null : "Correct the margin first";
}

/** By how much a page of `size` is scaled to fit a cell; not above 0 if there is no room for one. */
function factorOf({ columns, margin, rows, sheet }: Layout, size: Size): number {
  const [width, height] = [
    (sheet.width - margin * (columns + 1)) / columns,
    (sheet.height - margin * (rows + 1)) / rows,
  ];
  return Math.min(width / size.width, height / size.height);
}

/** The layout that `settings`, which have no problem, give pages of `sizes`: their largest; null if there is no room. */
export function layoutOf(settings: Settings, sizes: readonly Size[]): Layout | null {
  const { columns, orientation, paper, preset, rows } = settings;
  const [across, down] = preset === null ? [columns ?? 1, rows ?? 1] : GRIDS[preset];
  const grids = [[across, down] as const, ...(preset === null || across === down ? [] : [[down, across] as const])];
  const margin = (settings.margin ?? 0) * MM;
  let best: Layout | null = null;
  let largest = 0;
  for (const [wide, tall] of grids) {
    // Of two as good, the sheet lies as its cells do.
    for (const landscape of wide > tall ? [true, false] : [false, true]) {
      if (orientation === "auto" || landscape === (orientation === "landscape")) {
        const layout = { columns: wide, margin, rows: tall, sheet: paperSize(paper, landscape) };
        const total = sizes.reduce((sum, size) => sum + factorOf(layout, size), 0);
        if (total > largest) {
          best = layout;
          largest = total;
        }
      }
    }
  }
  return best;
}

export function sheetsOf({ columns, rows }: Layout, pages: number): number {
  return Math.ceil(pages / (columns * rows));
}
