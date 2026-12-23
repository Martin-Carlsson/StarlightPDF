// A listbox whose options the user selects and reorders by pointer or keyboard, over UI SDK's behaviours.
import {
  type ChangeDetails,
  createChange,
  createFocusRecovery,
  createReorder,
  createRovingFocus,
  createSelection,
  definePrimitive,
  elements,
  type ReorderDraft,
  sourceOf,
  spatialMove,
} from "@ui-sdk/core";
import { createParts } from "@ui-sdk/svelte/primitive";

const GLIDE = 200;

interface ArrangerOptions {
  /** What screen readers hear for an item's key. */
  label?: (key: string) => string;
  /** Delete or Backspace was pressed on an item; gets the selection if it holds the item, else the item. */
  onRemove?: (keys: string[]) => void;
  /** An item was double-clicked. */
  onOpen?: (key: string) => void;
  onSelectedChange?: (selected: string[], details: ChangeDetails) => void;
  onValueChange?: (value: string[], details: ChangeDetails) => void;
  /** Unset: `grid`. */
  orientation?: "grid" | "vertical";
  selected?: string[];
  /** The items' keys, in order. */
  value?: string[];
}

interface ArrangerState {
  focused: string | null;
  moving: ReorderDraft | null;
  selected: string[];
  value: string[];
}

interface ItemProps {
  index: number;
  value: string;
}

/** Runs `commit`, sliding each of `list` from its old place to its new one. */
function glide(list: () => { el: HTMLElement; key: string }[], commit: () => void): void {
  if (matchMedia("(prefers-reduced-motion: reduce)").matches) {
    commit();
    return;
  }
  const before = new Map(list().map(({ el, key }) => [key, el.getBoundingClientRect()]));
  commit();
  // Svelte has rendered by then.
  requestAnimationFrame(() => {
    for (const { el, key } of list()) {
      const from = before.get(key);
      const to = el.getBoundingClientRect();
      if (from !== undefined && (from.x !== to.x || from.y !== to.y)) {
        el.animate(
          { transform: [`translate(${from.x - to.x}px, ${from.y - to.y}px)`, "none"] },
          { duration: GLIDE, easing: "ease-out" },
        );
      }
    }
  });
}

const arranger = definePrimitive({
  api: (context) => {
    const change = createChange(context);
    function isGrid(): boolean {
      return context.options().orientation !== "vertical";
    }
    const roving = createRovingFocus<ArrangerState, ItemProps>(context, {
      key: "focused",
      slot: "item",
      ...(isGrid() ? { move: spatialMove() } : {}),
    });
    const selection = createSelection(context, {
      key: "selected",
      multiple: () => true,
      order: () => context.store.get().value,
      set: (selected, details) => change("selected", selected, details),
    });
    /** The keys an action on `key` takes. */
    function group(key: string): string[] {
      const { selected, value } = context.store.get();
      return selected.includes(key) ? value.filter((other) => selected.includes(other)) : [key];
    }
    const reorder = createReorder(context, {
      draft: "moving",
      group,
      key: "value",
      label: (key) => context.options().label?.(key),
      orientation: () => (isGrid() ? "grid" : "vertical"),
      preview: true,
      set: (value, details) => change("value", value, details),
      slot: "item",
      step: (commit) => {
        glide(() => elements(context, "item"), commit);
      },
    });
    return {
      keydown(event: KeyboardEvent, key: string, el: HTMLElement): void {
        if (context.store.get().moving?.key || event.key === "Enter") {
          reorder.keydown(event, key);
          return;
        }
        const details = { event, reason: "list-navigation" } as const;
        if (event.key === " ") {
          event.preventDefault();
          selection.toggle(key, details);
        } else if (event.key === "a" && (event.ctrlKey || event.metaKey)) {
          event.preventDefault();
          selection.toggleAll(details);
        } else if (event.key === "Escape") {
          change("selected", [], details);
        } else if (event.key === "Delete" || event.key === "Backspace") {
          event.preventDefault();
          context.options().onRemove?.(group(key));
        } else {
          const moved = roving.keydown(event, el);
          if (moved?.shift) {
            selection.extend(moved.key, { ...details, from: moved.from });
          }
        }
      },
      open(key: string): void {
        context.options().onOpen?.(key);
      },
      /** A click takes the item alone, with Shift a range; with Ctrl or Command, or by touch, it adds or removes it. */
      pick(key: string, event: Event = new MouseEvent("click")): void {
        const details = { event, reason: "item-press" } as const;
        const { ctrlKey, metaKey, shiftKey } = event instanceof MouseEvent ? event : new MouseEvent("click");
        if (shiftKey) {
          selection.extend(key, { ...details, from: context.store.get().focused });
        } else if (ctrlKey || metaKey || sourceOf(event) === "touch") {
          selection.toggle(key, details);
        } else {
          selection.choose(key, details);
        }
      },
      recovery: createFocusRecovery<ItemProps>({
        fallback: ({ props }) => {
          const items = roving.items();
          return (items[props.index] ?? items.at(-1))?.el;
        },
      }),
      reorder,
      roving,
    };
  },
  controlled: ["value", "selected"],
  name: "arranger",
  options: {
    label: "action",
    onOpen: "callback",
    onRemove: "callback",
    onSelectedChange: "callback",
    onValueChange: "callback",
    orientation: "string",
    selected: "list",
    value: "list",
  },
  slots: (slot) => ({
    item: slot<ItemProps>({
      attrs: (state, { api, key, ...part }) => ({
        "aria-selected": String(state.selected.includes(key)),
        "data-moving": api.reorder.moving(state, key) ? "" : undefined,
        "data-selected": state.selected.includes(key) ? "" : undefined,
        tabindex: api.roving.tabIndex(state, { key, ...part }),
      }),
      bind: (el, part) => {
        const cleanups = [
          part.api.roving.bind(el, part),
          part.api.reorder.bind(el, part),
          part.api.recovery.bind(el, part),
        ];
        return () => {
          for (const cleanup of cleanups) {
            cleanup();
          }
        };
      },
      focus: "roving",
      on: {
        dblclick: (_, { api, key }) => {
          api.open(key);
        },
        keydown: (event, { api, el, key }) => {
          if (el) {
            api.keydown(event, key, el);
          }
        },
        pointerdown: (event, { api, key }) => {
          api.reorder.pointerdown(event, key);
        },
      },
      press: ({ api, key }, event) => {
        api.pick(key, event);
      },
      props: { index: "number", value: "string" },
      role: "option",
    }),
    root: slot<object, { order: string[] }>({
      attrs: () => ({ "aria-multiselectable": "true" }),
      keys: { none: "The items handle them, as focus is on them." },
      role: "listbox",
      state: (state, { api }) => ({ order: api.reorder.order(state) }),
    }),
  }),
  state: (options: ArrangerOptions): ArrangerState => ({
    focused: null,
    moving: null,
    selected: options.selected ?? [],
    value: options.value ?? [],
  }),
  sync: ({ selected, value }) => ({
    ...(selected === undefined ? {} : { selected }),
    ...(value === undefined ? {} : { value }),
  }),
});

/** Its content is given `order`, the keys to render, which differs from `value` while items move. */
export const { Root: Arranger, Item: ArrangerItem } = createParts(arranger, { item: "li", root: "ol" });

/** `order` with each of `keys` one place earlier, or later if `by` is 1; those at the end stay. */
export function shifted(order: readonly string[], keys: ReadonlySet<string>, by: -1 | 1): string[] {
  const moved = by === 1 ? order.toReversed() : [...order];
  for (const [index, key] of moved.entries()) {
    const before = moved[index - 1];
    if (before !== undefined && keys.has(key) && !keys.has(before)) {
      moved.splice(index - 1, 2, key, before);
    }
  }
  return by === 1 ? moved.reverse() : moved;
}
