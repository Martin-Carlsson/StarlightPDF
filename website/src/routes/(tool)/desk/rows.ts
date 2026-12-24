// The bottom edge of a tray, which pulls out rows of its pages: UI SDK's resize of a box as high as the rows shown.
import {
  type ChangeDetails,
  createChange,
  createResize,
  definePrimitive,
  type ResizeBox,
  type ResizeDraft,
} from "@ui-sdk/core";
import { createParts } from "@ui-sdk/svelte/primitive";
import { counted } from "./names.ts";

/** The one box, by its one edge. */
const [BOX, EDGE] = ["rows", "s"] as const;
/** How near whole rows a drag holds to them, in rows. */
const HOLD = 0.2;
const LARGE_STEP = 3;

interface RowsOptions {
  /** As many as show every page. */
  max?: number;
  onRowsChange?: (rows: number, details: ChangeDetails) => void;
  /** Gets the rows a drag shows, whole or not, and null once it ends. */
  onPull?: (rows: number | null) => void;
  /** In pixels. */
  rowHeight?: number;
  rows?: number;
}

interface RowsState {
  draft: ResizeDraft | null;
  max: number;
  rows: number;
}

function boxOf(rows: number): ResizeBox {
  return { height: rows, width: 1, x: 0, y: 0 };
}

const rowsEdge = definePrimitive({
  api: (context) => {
    const change = createChange(context);
    return {
      resize: createResize<RowsState>(context, {
        boxes: ({ rows }) => ({ [BOX]: boxOf(rows) }),
        draft: "draft",
        largeStep: () => LARGE_STEP,
        max: () => boxOf(context.store.get().max),
        // The value says it.
        message: () => "",
        onDraftChange: (draft) => context.options().onPull?.(draft?.box.height ?? null),
        scale: () => context.options().rowHeight ?? 1,
        set: (boxes, details) => change("rows", boxes[BOX]?.height ?? 1, details),
        snap: (box) => {
          const whole = Math.round(box.height);
          return Math.abs(box.height - whole) < HOLD ? boxOf(whole) : box;
        },
      }),
      /** Shows all pages, or if it does, one row. */
      toggle(event: Event): void {
        const { max, rows } = context.store.get();
        change("rows", rows < max ? max : 1, { event, reason: "item-press" });
      },
    };
  },
  controlled: ["rows"],
  name: "rows",
  options: {
    max: "number",
    onPull: "callback",
    onRowsChange: "callback",
    rowHeight: "number",
    rows: "number",
  },
  slots: (slot) => ({
    root: slot({
      attrs: (state, { api }) => {
        const rows = Math.round(api.resize.box(state, BOX)?.height ?? 1);
        return {
          "aria-orientation": "horizontal",
          "aria-valuemax": String(state.max),
          "aria-valuemin": "1",
          "aria-valuenow": String(rows),
          "aria-valuetext": counted(rows, "row"),
          "data-dragging": state.draft ? "" : undefined,
          tabindex: "0",
        };
      },
      focus: "tab-stop",
      on: {
        dblclick: (event, { api }) => {
          api.toggle(event);
        },
        keydown: (event, { api }) => {
          if (event.key === "Enter") {
            event.preventDefault();
            api.toggle(event);
          } else {
            api.resize.keydown(event, BOX, EDGE);
          }
        },
        pointerdown: (event, { api, el }) => {
          if (el) {
            api.resize.pointerdown(event, BOX, EDGE, el);
          }
        },
      },
      role: "separator",
    }),
  }),
  state: ({ max = 1, rows = 1 }: RowsOptions): RowsState => ({ draft: null, max, rows }),
  sync: ({ max, rows }) => ({ ...(max === undefined ? {} : { max }), ...(rows === undefined ? {} : { rows }) }),
});

export const { Root: RowsEdge } = createParts(rowsEdge, { root: "div" });
