// The desk's strips of pages: listboxes that share one selection and one drag, over UI SDK's behaviours. UI SDK's own
// transfer finds where a drop goes by vertical middles only, and its reorder has one list, so the drag is here.
import {
  bindDrag,
  bindDragPreview,
  type ChangeDetails,
  createAutoScroll,
  createChange,
  createFocusRecovery,
  createLasso,
  createRovingFocus,
  createSelection,
  type DragPreview,
  definePrimitive,
  dragThreshold,
  type LassoDraft,
  live,
  type RovingFocusMoveContext,
  sourceOf,
} from "@ui-sdk/core";
import { createParts } from "@ui-sdk/svelte/primitive";
import { type Drop, type Point, pageDrop, trayDrop } from "./drop.ts";
import { isEmpty } from "./empty.ts";
import { pageElement } from "./focus.ts";
import { counted } from "./names.ts";

export type Drag =
  { readonly file: string; readonly kind: "tray" } | { readonly ids: readonly string[]; readonly kind: "pages" };

interface Strip {
  readonly id: string;
  readonly pages: readonly { readonly id: string }[];
  /** Whether its pages can be focused only. */
  readonly shut: boolean;
}

interface StripsOptions {
  /** Something was dropped on a place that takes it. */
  onDropped?: (drag: Drag, drop: Drop) => void;
  /** A page has the focus. */
  onFocused?: (page: string) => void;
  /** Enter was pressed on a page, or it was double-clicked. */
  onOpen?: (page: string) => void;
  onSelectedChange?: (selected: string[], details: ChangeDetails) => void;
  /** Where files dragged over the page would go; null while there are none. */
  over?: { readonly drop: Drop | null } | null;
  selected?: readonly string[];
  strips?: readonly Strip[];
}

interface StripsState {
  drag: Drag | null;
  drop: Drop | null;
  focused: string | null;
  /** The box drawn to select what it touches. */
  lasso: LassoDraft | null;
  over: { readonly drop: Drop | null } | null;
  selected: readonly string[];
  strips: readonly Strip[];
}

interface PageProps {
  file: string;
  index: number;
  value: string;
}

/** A tray whose pages can neither go nor come. */
const SHUT = "[data-file][data-shut]";
const NONE = { drag: null, drop: null };

type Move = RovingFocusMoveContext<PageProps>;

function middleOf(el: HTMLElement): number {
  const { left, width } = el.getBoundingClientRect();
  return left + width / 2;
}

/** The page above `from`, or below if `by` is 1: in the next row of its file, else in the nearest of the next file. */
function pageBeyond({ from, items }: Move, by: -1 | 1): string | undefined {
  const ahead = by === 1 ? items : items.toReversed();
  const { file } = from.props;
  const { offsetTop } = from.el;
  // Pages of one file are placed in the same strip.
  const next = ahead
    .slice(ahead.findIndex(({ key }) => key === from.key))
    .find((item) => item.props.file !== file || (item.el.offsetTop - offsetTop) * by > 0);
  const row = items.filter((item) => item.props.file === next?.props.file && item.el.offsetTop === next.el.offsetTop);
  const middle = middleOf(from.el);
  const [near] = row
    .map(({ el, key }) => ({ aside: Math.abs(middleOf(el) - middle), key }))
    .toSorted((one, other) => one.aside - other.aside);
  return near?.key;
}

/** Left and Right go along the pages of a file, Up and Down between rows and files. */
function arrowMove({ altKey, ctrlKey, key, metaKey }: KeyboardEvent, move: Move): string | undefined {
  if (altKey || ctrlKey || metaKey) {
    return;
  }
  const { from, items } = move;
  if (key === "ArrowUp" || key === "ArrowDown") {
    return pageBeyond(move, key === "ArrowDown" ? 1 : -1);
  }
  if (key === "ArrowLeft" || key === "ArrowRight") {
    const at = items.findIndex((item) => item.key === from.key);
    const next = items[at + (key === "ArrowRight" ? 1 : -1)];
    return next?.props.file === from.props.file ? next.key : undefined;
  }
  return { End: items.at(-1), Home: items[0] }[key]?.key;
}

/** How much of the window the console covers, so that it scrolls from there. */
function covered(scroller: Element): { bottom: number; top: number } | undefined {
  const bar = document.querySelector(".console")?.getBoundingClientRect();
  if (scroller !== document.scrollingElement || !bar) {
    return;
  }
  const below = bar.top > innerHeight / 2;
  return { bottom: below ? innerHeight - bar.top : 0, top: below ? 0 : Math.max(0, bar.bottom) };
}

/** Whether `page` shows in its strip, and not only past its sides. */
function inSight(page: HTMLElement): boolean {
  const strip = page.closest(".strip")?.getBoundingClientRect();
  const { bottom, left, right, top } = page.getBoundingClientRect();
  return !strip || (right > strip.left && left < strip.right && bottom > strip.top && top < strip.bottom);
}

const strips = definePrimitive({
  api: (context) => {
    const change = createChange(context);
    const roving = createRovingFocus<StripsState, PageProps>(context, {
      key: "focused",
      move: arrowMove,
      slot: "page",
    });
    const selection = createSelection(context, {
      key: "selected",
      multiple: () => true,
      order: () => context.store.get().strips.flatMap(({ pages, shut }) => (shut ? [] : pages.map(({ id }) => id))),
      set: (selected, details) => change("selected", selected, details),
    });
    function isShut(page: string): boolean {
      return context.store.get().strips.some(({ pages, shut }) => shut && pages.some(({ id }) => id === page));
    }
    const lasso = createLasso<StripsState>(context, {
      draft: "lasso",
      message: (count) => `${counted(count, "page")} selected`,
      selectable: (page) => {
        const el = pageElement(page);
        return el !== null && !isShut(page) && inSight(el);
      },
      selected: () => [...context.store.get().selected],
      set: (selected, details) => change("selected", selected, details),
      slot: "page",
    });
    let release: (() => void) | undefined;
    context.onDestroy(() => release?.());
    /** Follows the pointer from `down` on `el`; `start` gives what it drags and what shows it. */
    function follow(
      down: PointerEvent,
      el: HTMLElement,
      start: () => { drag: Drag; find: (at: Point) => Drop | null; shown: HTMLElement },
    ): void {
      let dragged: ReturnType<typeof start> | undefined;
      let preview: DragPreview | undefined;
      let last: Point = { x: down.clientX, y: down.clientY };
      function find(): void {
        context.store.set({ drop: dragged?.find(last) ?? null });
      }
      const scroll = createAutoScroll({ ignore: () => preview?.el, inset: covered, onScroll: find });
      release = bindDrag(el, down, {
        cancelOnEscape: true,
        onEnd: (_, canceled) => {
          scroll.stop();
          preview?.remove();
          const { drag, drop } = context.store.get();
          context.store.set(NONE);
          if (drag && drop && !canceled) {
            context.options().onDropped?.(drag, drop);
          }
        },
        onMove: ({ x, y }) => {
          last = { x, y };
          preview?.move(x, y);
          scroll.update(x, y);
          find();
        },
        onStart: () => {
          dragged = start();
          const { left, top } = dragged.shown.getBoundingClientRect();
          preview = bindDragPreview(dragged.shown, last);
          // Where it is held, so that CSS can hang it from there.
          preview.el.style.setProperty("--hold-x", `${last.x - left}px`);
          preview.el.style.setProperty("--hold-y", `${last.y - top}px`);
          if (dragged.drag.kind === "pages" && dragged.drag.ids.length > 1) {
            preview.el.dataset["dragCount"] = String(dragged.drag.ids.length);
          }
          context.store.set({ drag: dragged.drag });
        },
        threshold: dragThreshold,
      });
    }
    let stops: { focused: string | null; of: readonly Strip[]; pages: ReadonlySet<string | undefined> } | undefined;
    return {
      focused(page: string): void {
        context.options().onFocused?.(page);
      },
      keydown(event: KeyboardEvent, page: string, el: HTMLElement): void {
        const details = { event, reason: "list-navigation" } as const;
        if (event.key === " ") {
          event.preventDefault();
          if (!isShut(page)) {
            selection.toggle(page, details);
          }
        } else if (event.key === "Enter") {
          event.preventDefault();
          context.options().onOpen?.(page);
        } else {
          const moved = roving.keydown(event, el);
          if (moved?.shift && !isShut(moved.key)) {
            selection.extend(moved.key, { ...details, from: moved.from });
          }
        }
      },
      lasso,
      open(page: string): void {
        context.options().onOpen?.(page);
      },
      /** A click takes the page alone, with Shift a range; with Ctrl or Command, or by touch, it adds or removes it. */
      pick(page: string, event: Event = new MouseEvent("click")): void {
        const details = { event, reason: "item-press" } as const;
        const { ctrlKey, metaKey, shiftKey } = event instanceof MouseEvent ? event : new MouseEvent("click");
        if (isShut(page)) {
          return;
        }
        if (shiftKey) {
          selection.extend(page, { ...details, from: context.store.get().focused });
        } else if (ctrlKey || metaKey || sourceOf(event) === "touch") {
          selection.toggle(page, details);
        } else {
          selection.choose(page, details);
        }
      },
      pressPage(event: PointerEvent, page: string, el: HTMLElement): void {
        const { selected } = context.store.get();
        // A finger scrolls the strip unless it is on a selected page.
        if (event.button !== 0 || el.closest(SHUT) || (event.pointerType === "touch" && !selected.includes(page))) {
          return;
        }
        follow(event, el, () => {
          if (!selected.includes(page)) {
            selection.choose(page, { event, reason: "item-press" });
          }
          return { drag: { ids: context.store.get().selected, kind: "pages" }, find: pageDrop, shown: el };
        });
      },
      pressTray(event: PointerEvent, file: string, el: HTMLElement): void {
        if (event.button === 0) {
          follow(event, el, () => ({
            drag: { file, kind: "tray" },
            find: (at) => trayDrop(at, file),
            shown: el.closest("header") ?? el,
          }));
        }
      },
      recovery: createFocusRecovery<PageProps>({
        fallback: ({ props }) => {
          const items = roving.items();
          const near = items.filter((item) => item.props.file === props.file);
          return (near[props.index] ?? near.at(-1) ?? items[0])?.el;
        },
      }),
      roving,
      /** Whether Tab stops at `page`: in each strip at the page focused, else at its first. */
      stopsAt({ focused, strips: of }: StripsState, page: string): boolean {
        if (stops?.of !== of || stops.focused !== focused) {
          const pages = of.map((strip) => strip.pages.find(({ id }) => id === focused)?.id ?? strip.pages[0]?.id);
          stops = { focused, of, pages: new Set(pages) };
        }
        return stops.pages.has(page);
      },
    };
  },
  controlled: ["selected"],
  live: ["lasso"],
  name: "desk",
  options: {
    onDropped: "callback",
    onFocused: "callback",
    onOpen: "callback",
    onSelectedChange: "callback",
    over: "value",
    selected: "list",
    strips: "value",
  },
  slots: (slot) => ({
    /** What drags a tray. Its menu does the same for the keyboard. */
    grip: slot<{ value: string }>({
      attrs: () => ({ "aria-hidden": "true" }),
      on: {
        pointerdown: (event, { api, el, key }) => {
          if (el) {
            api.pressTray(event, key, el);
          }
        },
      },
      props: { value: "string" },
    }),
    /** The box drawn. */
    lasso: slot({
      attrs: () => ({ "aria-hidden": "true" }),
      live: live((state, { api }) => ({ style: api.lasso.style(state) })),
    }),
    page: slot<PageProps>({
      attrs: ({ drag, drop, over, selected, ...state }, { api, key }) => ({
        "aria-selected": String(selected.includes(key)),
        "data-dragging": drag?.kind === "pages" && drag.ids.includes(key) ? "" : undefined,
        "data-drop": dropBeside(drop ?? over?.drop, key),
        "data-page": key,
        "data-selected": selected.includes(key) ? "" : undefined,
        tabindex: api.stopsAt({ drag, drop, over, selected, ...state }, key) ? "0" : "-1",
      }),
      bind: (el, part) => {
        const cleanups = [part.api.roving.bind(el, part), part.api.recovery.bind(el, part)];
        return () => {
          for (const cleanup of cleanups) {
            cleanup();
          }
        };
      },
      focus: "roving",
      live: live((state, { api, key }) => ({
        "data-lassoed": state.lasso && api.lasso.touches(state, key) ? "" : undefined,
      })),
      on: {
        dblclick: (_, { api, key }) => {
          api.open(key);
        },
        focus: (_, { api, key, store }) => {
          store.set({ focused: key });
          api.focused(key);
        },
        keydown: (event, { api, el, key }) => {
          if (el) {
            api.keydown(event, key, el);
          }
        },
        pointerdown: (event, { api, el, key }) => {
          if (el) {
            api.pressPage(event, key, el);
          }
        },
      },
      press: ({ api, key }, event) => {
        api.pick(key, event);
      },
      props: { file: "string", index: "number", value: "string" },
      role: "option",
    }),
    root: slot<object, { drag: Drag | null; drop: Drop | null }>({
      attrs: ({ drag, drop, over }) => ({
        "data-dragging": drag?.kind ?? (over ? "files" : undefined),
        "data-drop": (drop ?? over?.drop)?.kind,
      }),
      on: {
        // A finger scrolls there.
        pointerdown: (event, { api, el }) => {
          if (el && event.button === 0 && event.pointerType !== "touch" && isEmpty(event.target)) {
            api.lasso.pointerdown(event, el);
          }
        },
      },
      state: ({ drag, drop }) => ({ drag, drop }),
    }),
    strip: slot<{ value: string }>({
      attrs: () => ({ "aria-multiselectable": "true", "aria-orientation": "horizontal", "data-pages": "" }),
      keys: { none: "The pages handle them, as focus is on them." },
      props: { value: "string" },
      role: "listbox",
    }),
    tray: slot<{ value: string }>({
      attrs: ({ drag, drop, over }, { key }) => ({
        "data-dragging": drag?.kind === "tray" && drag.file === key ? "" : undefined,
        "data-drop": dropOn(drop ?? over?.drop, key),
        "data-file": key,
      }),
      props: { value: "string" },
    }),
  }),
  state: ({ selected = [], strips: found = [] }: StripsOptions): StripsState => ({
    ...NONE,
    focused: null,
    lasso: null,
    over: null,
    selected,
    strips: found,
  }),
  sync: ({ over = null, selected, strips: found }) => ({
    over,
    ...(selected === undefined ? {} : { selected }),
    ...(found === undefined ? {} : { strips: found }),
  }),
});

/** Which side of the page `key` shows `drop`. */
function dropBeside(drop: Drop | null | undefined, key: string): "after" | "before" | undefined {
  if (drop?.kind !== "pages") {
    return;
  }
  const { after, place } = drop;
  if (after === null) {
    return place.before === key ? "before" : undefined;
  }
  return after === key ? "after" : undefined;
}

/** How `drop` is on the tray of `file`: `before` it, `into` it, or at the `end` of its pages. */
function dropOn(drop: Drop | null | undefined, file: string): "before" | "end" | "into" | undefined {
  if (drop?.kind === "order") {
    return drop.before === file ? "before" : undefined;
  }
  if (drop?.kind === "append") {
    return drop.file === file ? "end" : undefined;
  }
  if (drop?.kind !== "pages" || drop.place.file !== file) {
    return;
  }
  return drop.place.before === null ? "end" : "into";
}

export const {
  Root: Strips,
  Grip: StripsGrip,
  Lasso: StripsLasso,
  Page: StripsPage,
  Strip: StripsStrip,
  Tray: StripsTray,
} = createParts(strips, { grip: "span", lasso: "div", page: "li", root: "div", strip: "ol", tray: "section" });
