// Starts the browser `STARLIGHTPDF_BROWSER` names on a page: chrome, the default, firefox or safari.
import { spawn } from "node:child_process";
import { chrome, SWITCHES } from "./chrome.mts";

/** The port safaridriver listens on. */
const PORT = "4444";

/** A started browser. */
export interface Started {
  /** Rejects once the browser exits or cannot open the page. */
  readonly failed: Promise<never>;
  stop(): Promise<void>;
}

/** Starts `file` with `args`. */
function start(file: string, args: readonly string[]): Started {
  const child = spawn(file, args, { stdio: "ignore" });
  const exited = new Promise<void>((done) => {
    child.once("exit", () => {
      done();
    });
    child.once("error", () => {
      done();
    });
  });
  return {
    failed: exited.then(() => {
      throw new Error(`${file} exited`);
    }),
    stop: async () => {
      if (child.exitCode === null && child.signalCode === null) {
        child.kill();
      }
      await exited;
    },
  };
}

/** The JSON safaridriver answers `method` on `path` with (WebDriver, 6). */
async function command(method: string, path: string, body?: unknown): Promise<string> {
  const response = await fetch(
    `http://localhost:${PORT}${path}`,
    body === undefined ? { method } : { body: JSON.stringify(body), method },
  );
  const text = await response.text();
  if (!response.ok) {
    throw new Error(`safaridriver: ${method} ${path}: ${text}`);
  }
  return text;
}

/** Waits, at most 10 seconds, until safaridriver answers. */
async function ready(): Promise<void> {
  for (let tries = 0; tries < 100; tries += 1) {
    try {
      await command("GET", "/status");
      return;
    } catch {
      await new Promise((done) => {
        setTimeout(done, 100);
      });
    }
  }
  throw new Error("safaridriver did not answer");
}

/** Starts Safari on `url` through safaridriver, as it takes no page or profile on its command line. */
function safari(url: string): Started {
  const driver = start("/usr/bin/safaridriver", ["-p", PORT]);
  let session: string | undefined;
  const open = async (): Promise<void> => {
    await ready();
    const made: { readonly value: { readonly sessionId: string } } = JSON.parse(
      await command("POST", "/session", { capabilities: { alwaysMatch: { browserName: "Safari" } } }),
    );
    session = `/session/${made.value.sessionId}`;
    const from = performance.now();
    await command("POST", `${session}/url`, { url }).finally(() => console.error(`navigation took ${performance.now() - from} ms`));
  };
  return {
    failed: Promise.race([driver.failed, open().then(async () => driver.failed)]),
    stop: async () => {
      if (session !== undefined) {
        // A session that cannot end must not hide why the test failed.
        await command("DELETE", session).catch(() => undefined);
      }
      await driver.stop();
    },
  };
}

/** Starts each browser on a URL with a fresh profile directory. */
const BROWSERS = new Map<string, (url: string, profile: string) => Started>([
  ["chrome", (url, profile) => start(chrome(), [...SWITCHES, `--user-data-dir=${profile}`, url])],
  ["firefox", (url, profile) => start("firefox", ["--headless", "--no-remote", "--profile", profile, url])],
  ["safari", safari],
]);

/** The name of the browser to test. */
export const BROWSER = process.env["STARLIGHTPDF_BROWSER"] ?? "chrome";

const starts = BROWSERS.get(BROWSER);
if (starts === undefined) {
  throw new Error(`STARLIGHTPDF_BROWSER: no browser ${BROWSER}`);
}
/** Starts {@link BROWSER} on a URL with a fresh profile directory. */
export const launch = starts;

/** The browser whose user agent is `agent`: Chrome's also says Safari, after its own name. */
export function named(agent: string): string | undefined {
  return /Chrome|Firefox|Safari/u.exec(agent)?.[0].toLowerCase();
}
