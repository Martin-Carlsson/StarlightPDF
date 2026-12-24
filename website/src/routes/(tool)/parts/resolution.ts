import { wholeProblem } from "./whole.ts";

/** In pixels per inch: the stops of parts/ResolutionField.svelte, evenly apart on its slider. */
export const STOPS: readonly number[] = [72, 150, 300, 600];

const LAST = STOPS.length - 1;
const [LEAST = 0] = STOPS;
const MOST = STOPS[LAST] ?? 0;
/** Beside an end stop: at it, going there would be no change. */
const BESIDE = 0.001;

/** What is wrong with a resolution, null while its field is empty. */
export function problemOf(resolution: number | null): string | undefined {
  return wholeProblem(resolution, 1, MOST);
}

/** Where `resolution` is on the slider: the index of its stop, or between those of two. */
export function placeOf(resolution: number | null): number {
  if (resolution === null || resolution < LEAST) {
    return BESIDE;
  }
  if (resolution > MOST) {
    return LAST - BESIDE;
  }
  const after = STOPS.findIndex((stop) => stop >= resolution);
  const [from = LEAST, to = LEAST] = STOPS.slice(Math.max(after - 1, 0), after + 1);
  return after === 0 ? 0 : after - (to - resolution) / (to - from);
}
