// A page to draw boxes on, and to move, resize and remove them by pointer or keyboard, over UI SDK's behaviours.
import {
  type ChangeDetails,
  createChange,
  createResize,
  definePrimitive,
  type ResizeBox,
  type ResizeDraft,
  type ResizeHandle,
  resizeMessage,
} from "@ui-sdk/core";
import { createParts } from "@ui-sdk/svelte/primitive";
import type { Size } from "../../library.ts";
import { type Point, pointOn, pulled } from "./geometry.ts";

/** Points an arrow key moves by, and once held. */
const STEP = 1;
const HELD_STEP = 10;
/** What a drop rounds to, in points: too little to see, as a box must cover what was drawn over. */
const FINE_STEP = 1 / 1024;
const ARROWS: ReadonlyMap<string, readonly [x: number, y: number]> = new Map([
  ["ArrowDown", [0, 1]],
  ["ArrowLeft", [-1, 0]],
  ["ArrowRight", [1, 0]],
  ["ArrowUp", [0, -1]],
]);

export type Boxes = Record<string, ResizeBox>;

interface RedactorOptions {
  /** The page's boxes by key, in points from its top-left. */
  boxes?: Boxes;
  /** What screen readers hear for a box's key. */
  label?: (key: string) => string;
  onBoxesChange?: (boxes: Boxes, details: ChangeDetails) => void;
  /** Delete or Backspace was pressed on a box. */
  onRemove?: (key: string) => void;
  onSelectedChange?: (selected: string | null, details: ChangeDetails) => void;
  selected?: string | null;
  /** The page's, in points. */
  size?: Size;
}

interface RedactorState {
  boxes: Boxes;
  draft: ResizeDraft | null;
  /** Points per CSS pixel. */
  scale: number;
  selected: string | null;
}

/** What a drag took hold of: a box as it was, by a corner or whole, from a point of the page. */
interface Grip {
  readonly box: ResizeBox;
  readonly from: Point;
  readonly handle: ResizeHandle;
}

interface HandleProps {
  box: string;
  corner: ResizeHandle;
  id: string;
}

const redactor = definePrimitive({
  api: (context) => {
    const change = createChange(context);
    function size(): Size {
      return context.options().size ?? { height: 1, width: 1 };
    }
    let grip: Grip | null = null;
    function pointAt(event: PointerEvent): Point {
      const page = context.element("root")?.getBoundingClientRect() ?? new DOMRect(0, 0, 1, 1);
      return pointOn(page, size(), { x: event.clientX, y: event.clientY });
    }
    const resize = createResize(context, {
      bounds: () => ({ bottom: size().height, left: 0, right: size().width, top: 0 }),
      boxes: (state) => state.boxes,
      draft: "draft",
      label: (key) => context.options().label?.(key),
      message: ({ box, ...rest }) =>
        resizeMessage({
          ...rest,
          box: {
            height: Math.round(box.height),
            width: Math.round(box.width),
            x: Math.round(box.x),
            y: Math.round(box.y),
          },
        }),
      set: (boxes, details) => change("boxes", boxes, details),
      // UI SDK follows the pointer in the window, which is not where the page is once it scrolls.
      snap: (box, { event }) => {
        if (grip === null) {
          return box;
        }
        const { x, y } = pointAt(event);
        return pulled(grip.box, grip.handle, { x: x - grip.from.x, y: y - grip.from.y }, size());
      },
      step: () => FINE_STEP,
    });
    /** Takes hold for a press that may start a drag; one more finger does not. */
    function hold(event: PointerEvent, handle: ResizeHandle, key?: string): Point {
      const from = pointAt(event);
      if (event.isPrimary && context.store.get().draft === null) {
        const box = key === undefined ? undefined : context.store.get().boxes[key];
        grip = { box: box ?? { ...from, height: 0, width: 0 }, from, handle };
      }
      return from;
    }
    return {
      draw(event: PointerEvent, el: HTMLElement): void {
        resize.surfacePointerdown(event, crypto.randomUUID(), hold(event, "se"), el);
      },
      grab(event: PointerEvent, key: string, handle: ResizeHandle, el: HTMLElement): void {
        hold(event, handle, key);
        resize.pointerdown(event, key, handle, el);
      },
      keydown(event: KeyboardEvent, key: string): void {
        const arrow = ARROWS.get(event.key);
        if (event.key === "Delete" || event.key === "Backspace") {
          event.preventDefault();
          context.options().onRemove?.(key);
        } else if (arrow && !(event.altKey || event.ctrlKey || event.metaKey)) {
          event.preventDefault();
          const by = event.repeat ? HELD_STEP : STEP;
          const [x, y] = arrow;
          resize.resizeBy(key, event.shiftKey ? "se" : "move", x * by, y * by, { event, reason: "resize-key" });
        }
      },
      measure(el: HTMLElement): void {
        const { width } = el.getBoundingClientRect();
        // Hidden with its tool, it has none.
        if (width > 0) {
          context.store.set({ scale: size().width / width });
        }
      },
      select(selected: string | null, event: Event, reason: "focus-in" | "item-press" = "item-press"): void {
        change("selected", selected, { event, reason });
      },
    };
  },
  controlled: ["boxes", "selected"],
  name: "redactor",
  options: {
    boxes: "value",
    label: "action",
    onBoxesChange: "callback",
    onRemove: "callback",
    onSelectedChange: "callback",
    selected: "string",
    size: "value",
  },
  slots: (slot) => ({
    box: slot<{ value: string }>({
      attrs: (state, { key }) => ({
        "aria-pressed": String(state.selected === key),
        "data-selected": state.selected === key ? "" : undefined,
        tabindex: "0",
      }),
      focus: "tab-stop",
      on: {
        focus: (event, { api, key }) => {
          api.select(key, event, "focus-in");
        },
        keydown: (event, { api, key }) => {
          api.keydown(event, key);
        },
        pointerdown: (event, { api, el, key }) => {
          if (el) {
            api.grab(event, key, "move", el);
          }
        },
      },
      press: ({ api, key }, event = new MouseEvent("click")) => {
        api.select(key, event);
      },
      props: { value: "string" },
      role: "button",
    }),
    handle: slot<HandleProps>({
      attrs: (_state, { props }) => ({ "aria-hidden": "true", "data-corner": props.corner }),
      on: {
        // Leaves the focus on the box.
        mousedown: (event) => {
          event.preventDefault();
        },
        pointerdown: (event, { api, el, props }) => {
          if (el) {
            api.grab(event, props.box, props.corner, el);
          }
        },
      },
      props: { box: "string", corner: "string", id: "string" },
    }),
    root: slot<object, { boxes: Boxes; scale: number }>({
      bind: (el, { api }) => {
        const observer = new ResizeObserver(() => {
          api.measure(el);
        });
        api.measure(el);
        observer.observe(el);
        return () => {
          observer.disconnect();
        };
      },
      on: {
        pointerdown: (event, { api, el }) => {
          if (el && event.target === el) {
            api.select(null, event);
            api.draw(event, el);
          }
        },
      },
      role: "group",
      state: ({ boxes, draft, scale }) => ({
        boxes: draft ? { ...boxes, [draft.key]: draft.box } : boxes,
        scale,
      }),
    }),
  }),
  state: (options: RedactorOptions): RedactorState => ({
    boxes: options.boxes ?? {},
    draft: null,
    scale: 1,
    selected: options.selected ?? null,
  }),
  sync: ({ boxes, selected }) => ({
    ...(boxes === undefined ? {} : { boxes }),
    ...(selected === undefined ? {} : { selected }),
  }),
});

/** Its content is given `boxes`, those to render, a box being drawn included, and `scale`, points per CSS pixel. */
export const {
  Root: Redactor,
  Box: RedactorBox,
  Handle: RedactorHandle,
} = createParts(redactor, { box: "rect", handle: "rect", root: "svg" });
