// A name that turns into an input to change it, over UI SDK's inline edit.
import { createInlineEdit, definePrimitive } from "@ui-sdk/core";
import { createParts } from "@ui-sdk/svelte/primitive";

const ONLY = "name";

interface RenameOptions {
  /** Gets what was typed. */
  commit?: (name: string) => void;
  /** What the input starts with. */
  name?: string;
}

interface RenameState {
  editing: string | null;
}

const rename = definePrimitive({
  api: (context) => ({
    edit: createInlineEdit<RenameState>(context, {
      commit: (_, text) => {
        context.options().commit?.(text);
        return true;
      },
      key: "editing",
      value: () => context.options().name ?? "",
    }),
  }),
  name: "rename",
  options: { commit: "action", name: "string" },
  slots: (slot) => ({
    input: slot({
      bind: (el, { api }) => api.edit.bindInput(el as HTMLInputElement),
      focus: "tab-stop",
      on: {
        focusout: (event, { api }) => {
          api.edit.end("focus-out", event);
        },
        keydown: (event, { api }) => {
          api.edit.inputKeydown(event);
        },
      },
      present: ({ editing }) => editing !== null,
    }),
    root: slot<object, { editing: boolean }>({ state: ({ editing }) => ({ editing: editing !== null }) }),
    trigger: slot({
      attrs: () => ({ type: "button" }),
      focus: "tab-stop",
      on: {
        keydown: (event, { api }) => {
          if (event.key === "F2") {
            api.edit.keydown(event, ONLY);
          }
        },
      },
      present: ({ editing }) => editing === null,
      press: ({ api }, event) => {
        api.edit.start(ONLY, event ? { event, reason: "imperative" } : { reason: "imperative" });
      },
      role: "button",
    }),
  }),
  state: (_: RenameOptions): RenameState => ({ editing: null }),
});

/** Its content is given `editing`. */
export const {
  Root: Rename,
  Input: RenameInput,
  Trigger: RenameTrigger,
} = createParts(rename, { input: "input", root: "span", trigger: "button" });
