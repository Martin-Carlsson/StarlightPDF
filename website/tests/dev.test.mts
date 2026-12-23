// The dev server, started as `vite dev` on a free port, beside any dev server already running.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { join, resolve } from "node:path";
import { it } from "node:test";
import { SAVED, save } from "./library.mts";

const WEBSITE = resolve(import.meta.dirname, "..");
const WASM = resolve(WEBSITE, "../target/website/package/wasm/starlightpdf_javascript_bg.wasm");
const ARGS = ["dev", "--port", "0", "--bypass-lock"];
// The port between the escape sequences Vite colours it with in CI; the slash ends it, as a chunk may split it.
const PORT = /http:\/\/localhost:(?:\D\[\d+m)?(?<port>\d+)(?:\D\[\d+m)?\//u;
const LIMIT = 60_000;
// Of each step, so that a stuck one fails and the server is stopped before LIMIT.
const STEP_LIMIT = 20_000;
const STDERR_LIMIT = 4096;
const OK = 200;

/** Runs `use` with the origin of a dev server. */
async function withDev(use: (origin: string) => Promise<void>): Promise<void> {
  const server = spawn(join(WEBSITE, "node_modules", ".bin", "vite"), ARGS, {
    cwd: WEBSITE,
    stdio: ["ignore", "pipe", "pipe"],
  });
  let timer: ReturnType<typeof setTimeout> | undefined;
  try {
    const listening = await new Promise<string>((done, fail) => {
      const decoders = { stderr: new TextDecoder(), stdout: new TextDecoder() };
      let stderr = "";
      let stdout = "";
      server.stderr?.on("data", (chunk) => {
        stderr = `${stderr}${decoders.stderr.decode(chunk, { stream: true })}`.slice(-STDERR_LIMIT);
      });
      server.stdout?.on("data", (chunk) => {
        stdout = `${stdout}${decoders.stdout.decode(chunk, { stream: true })}`;
        const { port } = PORT.exec(stdout)?.groups ?? {};
        if (port !== undefined) {
          done(`http://localhost:${port}`);
        }
      });
      server.once("error", fail);
      server.once("close", () => {
        fail(new Error(`vite dev exited before it listened; the end of its stderr:\n${stderr}`));
      });
      timer = setTimeout(() => {
        fail(new Error(`vite dev did not listen in ${STEP_LIMIT} ms; the end of its stderr:\n${stderr}`));
      }, STEP_LIMIT);
    });
    await use(listening);
  } finally {
    clearTimeout(timer);
    server.kill();
  }
}

it("the dev server serves the library's WebAssembly module", { timeout: LIMIT }, async () => {
  await withDev(async (origin) => {
    const response = await fetch(`${origin}/@fs${WASM}`, { signal: AbortSignal.timeout(STEP_LIMIT) });
    assert.equal(response.status, OK);
  });
});

it("vite dev saves with a progress callback on the main thread", { timeout: LIMIT }, async () => {
  await withDev(async (origin) => {
    assert.deepEqual(await save(`${origin}/`), SAVED);
  });
});
