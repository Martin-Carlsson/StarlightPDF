// The worker a page's main thread runs the core in; each answer brings its call's id.
import type { Name } from "./core.js";

const core = import("./core.js");

addEventListener("message", (event: MessageEvent<{ arg: never; id: number; name: Name }>) => {
  const { arg, id, name } = event.data;
  core
    .then(
      ({ perform }) => ({ id, ok: perform(name, arg) }),
      (error: unknown) => ({ id, unloaded: `the StarlightPDF WebAssembly failed to load: ${String(error)}` }),
    )
    .then(
      (reply) => {
        // Moves, not copies, a sink's bytes.
        postMessage(reply, { transfer: "ok" in reply && reply.ok instanceof Uint8Array ? [reply.ok.buffer] : [] });
      },
      (error: unknown) => {
        postMessage({ error, id });
      },
    );
});
