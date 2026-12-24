// What the tool sounds and feels like under the hand.
import { sound, vibration } from "./preferences.ts";
import { play, type Voice } from "./sound.ts";

/** In milliseconds: on, off, on. */
const PATTERNS: Partial<Record<Voice, number | number[]>> = {
  back: 8,
  copy: 8,
  cut: [10, 45, 14],
  delete: 20,
  done: [12, 60, 20],
  down: 10,
  drop: 16,
  error: [30, 50, 30, 50, 30],
  land: 16,
  staple: [22, 25, 10],
  tick: 6,
  turn: 8,
  unlock: [8, 40, 18],
};
/** In milliseconds; closer than that they blur. */
const BETWEEN = 40;

let touched = false;
let last = 0;

function hear(voice: Voice): void {
  if (sound.get().value === "on") {
    play(voice);
  }
}

function shake(voice: Voice): void {
  const pattern = PATTERNS[voice];
  const now = performance.now();
  if (
    pattern !== undefined &&
    touched &&
    now - last > BETWEEN &&
    vibration.get().value === "on" &&
    // Else Chrome refuses it, with an error in the console.
    navigator.userActivation.hasBeenActive &&
    "vibrate" in navigator
  ) {
    last = now;
    navigator.vibrate(pattern);
  }
}

const SENSES = { sound: { give: hear, preference: sound }, vibration: { give: shake, preference: vibration } };
export type Sense = keyof typeof SENSES;

/** Sounds `voice`, and vibrates under a finger, as the user prefers. */
export function feel(voice: Voice): void {
  hear(voice);
  shake(voice);
}

/** Switches `sense`, then has it click: only once on does it give anything. */
export function turn(sense: Sense, on: boolean): void {
  const { give, preference } = SENSES[sense];
  preference.set(on ? "on" : "off");
  give("down");
}

/** Has `key` give `voice`, but for the sense it switches, which `turn` gives. */
function click(key: Element, voice: Voice): void {
  const switches = key.getAttribute("data-switches");
  for (const [sense, { give }] of Object.entries(SENSES)) {
    if (sense !== switches) {
      give(voice);
    }
  }
}

const KEYS =
  "button, [role=button], [role^=menuitem], [role=option][data-slot], [role=radio], [role=checkbox], [role=switch]";

/** The key that `target` is or is in, if it can be pressed; a page of the desk is none, nor what is on one in the editor. */
function keyAt(target: EventTarget | null): Element | null {
  const key = target instanceof Element ? target.closest(KEYS) : null;
  return key?.matches(":disabled, [aria-disabled=true], [data-page], [data-slot=board-box]") ? null : key;
}

let pointed: Element | null = null;

/** Marks `key` as pressed by a pointer, until a key is typed. */
function point(key: Element | null): void {
  pointed?.removeAttribute("data-pointed");
  key?.setAttribute("data-pointed", "");
  pointed = key;
}

export function pressed(event: PointerEvent): void {
  touched = event.pointerType === "touch";
  const key = event.button === 0 ? keyAt(event.target) : null;
  point(key);
  if (key) {
    click(key, "down");
  }
}

export function typed({ altKey, ctrlKey, key, metaKey, repeat, target }: KeyboardEvent): void {
  touched = false;
  // Not for a shortcut, which may be the system's.
  if (!(altKey || ctrlKey || metaKey || key === "Shift")) {
    point(null);
  }
  const on = !repeat && (key === "Enter" || key === " ") ? keyAt(target) : null;
  if (on) {
    click(on, "down");
  }
}

export function released({ target }: MouseEvent): void {
  const key = keyAt(target);
  if (key) {
    click(key, "up");
  }
}
