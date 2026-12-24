// How the desk moves when it changes. What is animated is inside the pages, whose boxes the drag measures, and nothing
// waits for it.
import { icon } from "../../../icon.ts";
import { desk, type Happening } from "../desk/desk.svelte.ts";
import type { Point } from "../desk/drop.ts";
import type { DeskFile } from "../desk/file.ts";
import { ICONS } from "../parts/icons.ts";

/** A page as it was before a change. */
interface Seen {
  readonly box: DOMRect;
  readonly file: string;
  readonly frame: HTMLElement;
  readonly turns: number;
  /** Where it is in the strip. */
  readonly x: number;
  readonly y: number;
}

/** A page on the screen. */
interface Shown extends Omit<Seen, "turns"> {
  readonly id: string;
}

const SLIDE = { duration: 180, easing: "cubic-bezier(0.2, 0.7, 0.2, 1)" };
const SETTLE = { duration: 160, easing: "ease-out" };
const FALL = { duration: 220, easing: "cubic-bezier(0.5, 0, 0.9, 0.5)" };
const SNIP = { duration: 260, easing: "ease-in-out" };
const STAPLE = { duration: 420, easing: "ease-out" };
/** At most so many pages fall at once. */
const FALLING = 24;
const QUARTER = 90;

/** Whether the user asks for less motion. */
function still(): boolean {
  return matchMedia("(prefers-reduced-motion: reduce)").matches;
}

/** The pages that show, by tray. */
function shown(): Shown[] {
  const found: Shown[] = [];
  for (const tray of document.querySelectorAll<HTMLElement>("[data-file]")) {
    const { bottom, top } = tray.getBoundingClientRect();
    const strip = tray.querySelector("[data-pages]")?.getBoundingClientRect();
    if (strip && bottom > 0 && top < innerHeight) {
      for (const page of tray.querySelectorAll<HTMLElement>("[data-page]")) {
        const frame = page.querySelector<HTMLElement>(".page-frame");
        const box = frame?.getBoundingClientRect();
        if (frame && box && box.right > 0 && box.left < innerWidth) {
          const [file, id] = [tray.dataset["file"] ?? "", page.dataset["page"] ?? ""];
          found.push({ box, file, frame, id, x: box.x - strip.x, y: box.y - strip.y });
        }
      }
    }
  }
  return found;
}

function turnsOf(files: readonly DeskFile[]): Map<string, number> {
  return new Map(files.flatMap(({ pages }) => pages.map(({ id, turns }) => [id, turns])));
}

/** Shows `ghost` over the page while it does `frames`, its middle at `at`. */
function haunt(ghost: HTMLElement, { x, y }: Point, frames: Keyframe[], timing: KeyframeAnimationOptions): void {
  ghost.classList.add("ghost");
  ghost.setAttribute("aria-hidden", "true");
  ghost.style.left = `${x}px`;
  ghost.style.top = `${y}px`;
  document.body.append(ghost);
  const played = ghost.animate(frames, { fill: "forwards", ...timing });
  played.onfinish = () => ghost.remove();
  played.oncancel = () => ghost.remove();
}

/** Lets the pages that are gone drop off the desk. */
function fall(before: ReadonlyMap<string, Seen>, left: ReadonlyMap<string, number>): void {
  const gone = [...before].filter(([id]) => !left.has(id)).slice(0, FALLING);
  for (const [index, [, { box, frame }]] of gone.entries()) {
    const ghost = document.createElement("div");
    const paper = frame.querySelector(".paper");
    if (paper) {
      ghost.append(paper.cloneNode(true));
      const lean = index % 2 === 0 ? 5 : -4;
      haunt(
        ghost,
        { x: box.x + box.width / 2, y: box.y + box.height / 2 },
        [{}, { opacity: 0, rotate: `${lean}deg`, translate: "0 4rem" }],
        FALL,
      );
    }
  }
}

/** Closes the scissors twice before the page that was at `box`. */
function snip({ height, x, y }: DOMRect): void {
  const ghost = document.createElement("div");
  ghost.innerHTML = icon(ICONS.split);
  const [open, shut] = [{ scale: "1 1" }, { scale: "1 0.5" }];
  haunt(ghost, { x, y: y + height / 2 }, [open, shut, open, shut, { opacity: 0, scale: "1 1" }], SNIP);
}

/** Drives a staple in before the page at `box`. */
function staple({ x, y }: DOMRect): void {
  const ghost = document.createElement("div");
  ghost.classList.add("staple");
  const driven = { opacity: 1, translate: "0 0" };
  haunt(
    ghost,
    { x, y },
    [{ opacity: 0, translate: "0 -1.25rem" }, { ...driven, offset: 0.25 }, { ...driven, offset: 0.7 }, { opacity: 0 }],
    STAPLE,
  );
}

/** Moves the page `now` from where it was, by what `happened`. */
function move(now: Shown, was: Seen | undefined, turns: number, dropped: boolean): void {
  const { file, frame, x, y } = now;
  if (!was) {
    frame.animate([{ opacity: 0, scale: 0.94 }, {}], SETTLE);
  } else if (was.turns !== turns) {
    const quarters = ((((turns - was.turns + 1) % 4) + 4) % 4) - 1;
    frame.animate([{ rotate: `${-QUARTER * quarters}deg` }, {}], SLIDE);
  } else if (dropped || was.file !== file) {
    frame.animate([{ rotate: "1.5deg", scale: 1.05 }, {}], SETTLE);
  } else if (Math.abs(was.x - x) + Math.abs(was.y - y) > 1) {
    frame.animate([{ translate: `${was.x - x}px ${was.y - y}px` }, {}], SLIDE);
  }
}

function play(before: ReadonlyMap<string, Seen>, files: ReadonlySet<string>, kind: Happening | undefined): void {
  for (const tray of document.querySelectorAll<HTMLElement>("[data-file]")) {
    if (!files.has(tray.dataset["file"] ?? "")) {
      tray.animate([{ opacity: 0, translate: "0 -0.5rem" }, {}], SETTLE);
    }
  }
  const turns = turnsOf(desk.files);
  const pages = shown();
  for (const page of pages) {
    if (files.has(page.file)) {
      const dropped = kind === "drop" && desk.selection.has(page.id);
      move(page, before.get(page.id), turns.get(page.id) ?? 0, dropped);
    }
  }
  if (kind === "staple") {
    const first = pages.find(({ file, id }) => before.has(id) && before.get(id)?.file !== file);
    if (first) {
      staple(first.box);
    }
  }
}

/** Animates every change of the desk until the function given is called. */
export function animate(): () => void {
  let heard = desk.happened;
  desk.changing = (files) => {
    const { files: old, happened } = desk;
    const kind = happened === heard ? undefined : happened?.kind;
    heard = happened;
    if (still()) {
      return;
    }
    const turns = turnsOf(old);
    const before = new Map(shown().map((page) => [page.id, { ...page, turns: turns.get(page.id) ?? 0 }]));
    const known = new Set(old.map(({ id }) => id));
    if (kind === "delete") {
      fall(before, turnsOf(files));
    } else if (kind === "cut") {
      const at = before.get(files.find(({ id }) => !known.has(id))?.pages[0]?.id ?? "");
      if (at) {
        snip(at.box);
      }
    }
    // The page has changed by then, and has not shown it yet.
    requestAnimationFrame(() => play(before, known, kind));
  };
  return () => {
    desk.changing = null;
  };
}
