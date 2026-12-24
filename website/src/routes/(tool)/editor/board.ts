// The page in the editor, over UI SDK's behaviours: it zooms and pans in its frame, and what is put on it is drawn, moved,
// resized and removed by pointer or keyboard.
import {
  type ChangeDetails,
  createChange,
  createController,
  createResize,
  createViewport,
  css,
  definePrimitive,
  type ResizeBox,
  type ResizeDraft,
  type ResizeHandle,
  resizeMessage,
  type Viewport,
} from "@ui-sdk/core";
import { createParts } from "@ui-sdk/svelte/primitive";
import type { Size } from "../library.ts";
import { drawn, MARGIN, type Point, placed, pointOn, pulled, scaled } from "./geometry.ts";

/** Points an arrow key moves by, and once held. */
const STEP = 1;
const HELD_STEP = 10;
/** What a drop rounds to, in points: too little to see, as a box must cover what was drawn over. */
const FINE_STEP = 1 / 1024;
/** CSS pixels an arrow key pans by. */
const PAN = 60;
/** CSS pixels per point at 100%. */
const PIXELS = 96 / 72;
const ZOOM_STEP = 1.25;
/** The least and most zoom, unless the whole page needs less, or more than a quarter of it. */
const [LEAST_ZOOM, MOST_ZOOM] = [0.1, 8];
const ARROWS: ReadonlyMap<string, readonly [x: number, y: number]> = new Map([
  ["ArrowDown", [0, 1]],
  ["ArrowLeft", [-1, 0]],
  ["ArrowRight", [1, 0]],
  ["ArrowUp", [0, -1]],
]);

export type Boxes = Readonly<Record<string, ResizeBox>>;

/** What the zoom keeps to as the frame changes: the whole page, its width, or neither. */
export type Fit = "page" | "width" | null;

export interface Zoom {
  readonly fit: Fit;
  /** The least and most it can be. */
  readonly range: readonly [least: number, most: number];
  /** 1 for 100%. */
  readonly zoom: number;
}

interface BoardOptions {
  /** What is on the page by key, in points from its top-left. */
  boxes?: Boxes;
  controller?: ReturnType<typeof createBoardController>;
  /** Whether a drag on the page draws a box; else it pans. */
  drawing?: boolean;
  /** Whether a box keeps its proportions. */
  keeps?: (key: string) => boolean;
  /** What screen readers hear for a box's key. */
  label?: (key: string) => string;
  onBoxesChange?: (boxes: Boxes, details: ChangeDetails) => void;
  /** Delete or Backspace was pressed on a box. */
  onRemove?: (key: string) => void;
  onSelectedChange?: (selected: string | null, details: ChangeDetails) => void;
  onZoom?: (zoom: Zoom) => void;
  selected?: string | null;
  /** The page's, in points. */
  size?: Size;
}

interface BoardState {
  boxes: Boxes;
  draft: ResizeDraft | null;
  drawing: boolean;
  fit: Fit;
  selected: string | null;
  size: Size;
  /** In CSS pixels, once the frame is measured. */
  view: Viewport | null;
}

/** What a drag took hold of: a box as it was, by a corner or whole, from a point of the page; or nothing, to draw one. */
interface Grip {
  readonly box: ResizeBox | null;
  readonly from: Point;
  readonly handle: ResizeHandle;
  readonly keeps: boolean;
}

interface HandleProps {
  box: string;
  corner: ResizeHandle;
  id: string;
}

const WHOLE: Viewport = { x: 0, y: 0, zoom: 1 };
const NOWHERE: Size = { height: 1, width: 1 };

/** The board, for what is beside it. */
export function createBoardController() {
  return createController<{
    /** The point of the page at `at` in the window, or null beside it. */
    find: (at: Point) => Point | null;
    /** Shows the whole page, or its width, from now on. */
    fit: (fit: "page" | "width") => void;
    /** Whether a button or finger is down on it. */
    held: () => boolean;
    /** Zooms or pans as `event` says; gives whether it did. */
    keydown: (event: KeyboardEvent) => boolean;
    /** The point of the page in the middle of what shows of it. */
    middle: () => Point;
    /** Fits the page to its frame again, at once. */
    refit: () => void;
    /** Goes to the top of the page, if it does not show whole; another one is shown. */
    restart: () => void;
    /** Brings a part of the page into view. */
    show: (part: ResizeBox) => void;
    zoomBy: (factor: number) => void;
    zoomTo: (zoom: number) => void;
  }>();
}

const board = definePrimitive({
  api: (context) => {
    const change = createChange(context);
    const { store } = context;
    let grip: Grip | null = null;
    let held = false;
    /** The key of the box drawn last, until that is told. */
    let fresh: string | null = null;
    /** The fingers on the frame, as last seen. */
    const fingers = new Map<number, PointerEvent>();
    /** Whether a drag that is under way pans. */
    let panning = false;

    function size(): Size {
      return context.options().size ?? NOWHERE;
    }
    /** The frame's; its box is not used, as that shrinks while the dialog opens. */
    function room(): Size {
      const frame = context.element("root");
      return { height: frame?.clientHeight ?? 0, width: frame?.clientWidth ?? 0 };
    }
    function range(): [least: number, most: number] {
      const whole = zoomFor("page");
      return [Math.min(LEAST_ZOOM, whole), Math.max(MOST_ZOOM, 4 * whole)];
    }
    function pixels(zoom: number): Size {
      const { height, width } = size();
      return { height: height * PIXELS * zoom, width: width * PIXELS * zoom };
    }
    function zoomFor(fit: "page" | "width"): number {
      const { height, width } = pixels(1);
      const frame = room();
      const wide = Math.max(1, frame.width - 2 * MARGIN) / width;
      return fit === "width" ? wide : Math.min(wide, Math.max(1, frame.height - 2 * MARGIN) / height);
    }
    function show(view: Viewport, fit: Fit): boolean {
      const { zoom } = view;
      const next = { ...placed(view, pixels(zoom), room()), zoom };
      const now = store.get();
      if (now.view && now.fit === fit && now.view.x === next.x && now.view.y === next.y && now.view.zoom === zoom) {
        return false;
      }
      store.set({ fit, view: next });
      if (now.view?.zoom !== zoom || now.fit !== fit) {
        context.options().onZoom?.({ fit, range: range(), zoom });
      }
      return true;
    }
    const viewport = createViewport(context, {
      key: "view",
      maxZoom: () => range()[1],
      minZoom: () => range()[0],
      set: (view) => show(view, view.zoom === store.get().view?.zoom ? store.get().fit : null),
      surface: () => context.element("root"),
    });
    /** Fits the page again, or keeps it where it is as far as it can be. */
    function refit(): void {
      const { fit, view } = store.get();
      if (room().width === 0) {
        // Not shown.
        return;
      }
      if (fit) {
        show({ x: MARGIN, y: fit === "width" && view ? view.y : MARGIN, zoom: zoomFor(fit) }, fit);
      } else if (view) {
        show(view, null);
      }
    }

    function pointAt(event: PointerEvent): Point {
      const page = context.element("page")?.getBoundingClientRect() ?? new DOMRect(0, 0, 1, 1);
      return pointOn(page, size(), { x: event.clientX, y: event.clientY });
    }
    function keeps(key: string): boolean {
      return context.options().keeps?.(key) ?? false;
    }
    const resize = createResize<BoardState>(context, {
      aspect: (key) => {
        const box = store.get().boxes[key];
        return box && keeps(key) ? box.width / box.height : undefined;
      },
      bounds: () => ({ bottom: size().height, left: 0, right: size().width, top: 0 }),
      boxes: (state) => state.boxes,
      draft: "draft",
      label: (key) => context.options().label?.(key),
      message: ({ box, ...rest }) => {
        if (rest.key === fresh) {
          fresh = null;
          return `${rest.label} drawn.`;
        }
        return resizeMessage({
          ...rest,
          box: {
            height: Math.round(box.height),
            width: Math.round(box.width),
            x: Math.round(box.x),
            y: Math.round(box.y),
          },
        });
      },
      set: (boxes, details) => change("boxes", boxes, details),
      // UI SDK follows the pointer in the window, which is not where the page is once it is panned or zoomed.
      snap: (box, { event }) => {
        if (grip === null) {
          return box;
        }
        const { x, y } = pointAt(event);
        const by = { x: x - grip.from.x, y: y - grip.from.y };
        if (grip.box === null) {
          return drawn(grip.from, by, size());
        }
        return grip.keeps && grip.handle !== "move"
          ? scaled(grip.box, grip.handle, by, size())
          : pulled(grip.box, grip.handle, by, size());
      },
      step: () => FINE_STEP,
    });
    /** Takes hold for a press that may start a drag; one more finger does not. */
    function hold(event: PointerEvent, handle: ResizeHandle, key?: string): Point {
      const from = pointAt(event);
      if (event.isPrimary && store.get().draft === null) {
        const box = key === undefined ? null : (store.get().boxes[key] ?? null);
        grip = { box, from, handle, keeps: key !== undefined && keeps(key) };
      }
      return from;
    }
    /** Brings a part of the page into view. */
    function bring({ height, width, x, y }: ResizeBox): void {
      const [left, top] = [x * PIXELS, y * PIXELS];
      viewport.reveal({ bottom: top + height * PIXELS, left, right: left + width * PIXELS, top });
    }
    function pan(event: PointerEvent): void {
      panning = true;
      viewport.pointerdown(event);
    }
    /** Has two fingers pinch, whatever the first had begun. */
    function press(event: PointerEvent): void {
      held = true;
      if (event.pointerType !== "touch") {
        return;
      }
      if (event.isPrimary) {
        fingers.clear();
        panning = false;
      }
      const [first] = fingers.values();
      fingers.set(event.pointerId, event);
      if (first) {
        event.stopImmediatePropagation();
        if (!panning) {
          const { pointerId, pointerType } = first;
          // UI SDK's way to give a drag up.
          document.dispatchEvent(new PointerEvent("pointercancel", { isPrimary: true, pointerId, pointerType }));
          pan(first);
        }
        viewport.pointerdown(event);
      }
    }
    return {
      bindFrame(el: HTMLElement): () => void {
        const stop = new AbortController();
        const early = { capture: true, signal: stop.signal };
        el.addEventListener("pointerdown", press, early);
        el.addEventListener(
          "pointermove",
          (event) => {
            held &&= event.buttons > 0;
            if (fingers.has(event.pointerId)) {
              fingers.set(event.pointerId, event);
            }
          },
          early,
        );
        function lift({ isTrusted, pointerId }: PointerEvent): void {
          if (isTrusted) {
            fingers.delete(pointerId);
            held = false;
          }
        }
        document.addEventListener("pointerup", lift, early);
        document.addEventListener("pointercancel", lift, early);
        const observer = new ResizeObserver(refit);
        refit();
        observer.observe(el);
        const unbind = viewport.bindPan(el);
        return () => {
          stop.abort();
          observer.disconnect();
          unbind();
        };
      },
      draw(event: PointerEvent, el: HTMLElement): void {
        const key = crypto.randomUUID();
        fresh = key;
        resize.surfacePointerdown(event, key, hold(event, "se"), el);
      },
      find(at: Point): Point | null {
        const page = context.element("page")?.getBoundingClientRect();
        const inside = page && at.x >= page.left && at.x <= page.right && at.y >= page.top && at.y <= page.bottom;
        return inside ? pointOn(page, size(), at) : null;
      },
      fit(fit: "page" | "width"): void {
        show({ x: MARGIN, y: MARGIN, zoom: zoomFor(fit) }, fit);
      },
      /** Has the page take keys, as a press does not focus it. */
      focus(): void {
        context.element("page")?.focus({ preventScroll: true });
      },
      grab(event: PointerEvent, key: string, handle: ResizeHandle, el: HTMLElement): void {
        hold(event, handle, key);
        resize.pointerdown(event, key, handle, el);
      },
      /** A key on a box. */
      handle(event: KeyboardEvent, key: string): void {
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
      held: () => held,
      keydown(event: KeyboardEvent): boolean {
        if (room().width === 0) {
          // Not shown.
          return false;
        }
        if (viewport.keydown(event)) {
          return true;
        }
        const arrow = ARROWS.get(event.key);
        const { view } = store.get();
        if (!(arrow && view) || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) {
          return false;
        }
        const [x, y] = arrow;
        const page = pixels(view.zoom);
        const frame = room();
        const over = x === 0 ? page.height - frame.height : page.width - frame.width;
        if (over + 2 * MARGIN < 1) {
          return false;
        }
        event.preventDefault();
        viewport.panBy(-x * PAN, -y * PAN);
        return true;
      },
      middle(): Point {
        const { bottom, left, right, top } = viewport.visible();
        const { height, width } = size();
        return {
          x: (Math.max(0, left / PIXELS) + Math.min(width, right / PIXELS)) / 2,
          y: (Math.max(0, top / PIXELS) + Math.min(height, bottom / PIXELS)) / 2,
        };
      },
      pan,
      refit,
      restart(): void {
        const { fit, view } = store.get();
        if (fit) {
          show({ x: MARGIN, y: MARGIN, zoom: zoomFor(fit) }, fit);
        } else if (view) {
          show({ ...view, y: MARGIN }, null);
        }
      },
      reveal(key: string): void {
        const box = store.get().boxes[key];
        if (box) {
          bring(box);
        }
      },
      select(selected: string | null, event: Event, reason: "focus-in" | "item-press" = "item-press"): void {
        change("selected", selected, { event, reason });
      },
      show: bring,
      wheel: viewport.wheel,
      zoomBy(factor: number): void {
        viewport.zoomBy(factor);
      },
      zoomTo(zoom: number): void {
        viewport.zoomTo(zoom);
      },
    };
  },
  controlled: ["boxes", "selected"],
  name: "board",
  options: {
    boxes: "value",
    controller: "value",
    drawing: "boolean",
    keeps: "action",
    label: "action",
    onBoxesChange: "callback",
    onRemove: "callback",
    onSelectedChange: "callback",
    onZoom: "callback",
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
          api.reveal(key);
        },
        keydown: (event, { api, key }) => {
          api.handle(event, key);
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
    page: slot<object, { boxes: Boxes; scale: number }>({
      attrs: ({ size, view }) => {
        const { x, y, zoom } = view ?? WHOLE;
        return {
          // Laid out as large as it shows, not scaled, so that its lines and handles keep their size.
          style: css({
            height: `${size.height * PIXELS * zoom}px`,
            transform: `translate(${x}px, ${y}px)`,
            visibility: view ? "visible" : "hidden",
            width: `${size.width * PIXELS * zoom}px`,
          }),
        };
      },
      role: "group",
      state: ({ boxes, draft, view }) => ({
        boxes: draft ? { ...boxes, [draft.key]: draft.box } : boxes,
        scale: view ? 1 / (PIXELS * view.zoom) : 0,
      }),
    }),
    root: slot({
      attrs: ({ drawing }) => ({ "data-drawing": drawing ? "" : undefined }),
      bind: (el, { api }) => api.bindFrame(el),
      on: {
        pointerdown: (event, { api, el, store }) => {
          const page = event.target instanceof Element && event.target.getAttribute("data-slot") === "board-page";
          if (!(el && (page || event.target === el))) {
            return;
          }
          api.select(null, event);
          api.focus();
          if (page && store.get().drawing && event.target instanceof Element) {
            api.draw(event, event.target as HTMLElement);
          } else {
            api.pan(event);
          }
        },
        wheel: (event, { api }) => {
          api.wheel(event);
        },
      },
    }),
  }),
  state: (options: BoardOptions): BoardState => ({
    boxes: options.boxes ?? {},
    draft: null,
    drawing: options.drawing ?? false,
    fit: "page",
    selected: options.selected ?? null,
    size: options.size ?? NOWHERE,
    view: null,
  }),
  sync: ({ boxes, drawing, selected, size }) => ({
    ...(boxes === undefined ? {} : { boxes }),
    ...(drawing === undefined ? {} : { drawing }),
    ...(selected === undefined ? {} : { selected }),
    ...(size === undefined ? {} : { size }),
  }),
});

export { ZOOM_STEP };

/** Its page's content is given `boxes`, those to render, a box being drawn included, and `scale`, points per CSS pixel. */
export const {
  Root: BoardFrame,
  Page: BoardPage,
  Box: BoardBox,
  Handle: BoardHandle,
} = createParts(board, { box: "rect", handle: "rect", page: "svg", root: "div" });
