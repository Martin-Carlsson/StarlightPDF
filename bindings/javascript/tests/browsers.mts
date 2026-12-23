// Starts the browser `STARLIGHTPDF_BROWSER` names on a page: chrome, the default, firefox or safari.
import { spawn } from "node:child_process";
import { chrome, SWITCHES } from "./chrome.mts";

/** Where safaridriver listens. */
const [HOST, PORT] = ["http://localhost", "4444"];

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

/** The value safaridriver answers `method` on `path` with (WebDriver, 6). */
async function command(method: string, path: string, body?: unknown): Promise<unknown> {
  const response = await fetch(
    `${HOST}:${PORT}${path}`,
    body === undefined ? { method } : { body: JSON.stringify(body), method },
  );
  const text = await response.text();
  if (!response.ok) {
    throw new Error(`safaridriver: ${method} ${path}: ${text}`);
  }
  const answer: { readonly value: unknown } = JSON.parse(text);
  return answer.value;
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
    const made = await command("POST", "/session", { capabilities: { alwaysMatch: { browserName: "Safari" } } });
    if (typeof made !== "object" || made === null || !("sessionId" in made)) {
      throw new Error(`safaridriver made no session: ${JSON.stringify(made)}`);
    }
    session = `/session/${String(made.sessionId)}`;
    await command("POST", `${session}/url`, { url });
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

/** Each browser's start on a URL with a fresh profile directory. */
const BROWSERS = new Map<string, (url: string, profile: string) => Started>([
  ["chrome", (url, profile) => start(chrome(), [...SWITCHES, `--user-data-dir=${profile}`, url])],
  ["firefox", (url, profile) => start("firefox", ["--headless", "--no-remote", "--profile", profile, url])],
  ["safari", safari],
]);

/** The name of the browser to test. */
export const BROWSER = process.env["STARLIGHTPDF_BROWSER"] ?? "chrome";

/** Starts {@link BROWSER} on `url` with the fresh `profile`. */
export function launch(url: string, profile: string): Started {
  const starts = BROWSERS.get(BROWSER);
  if (starts === undefined) {
    throw new Error(`STARLIGHTPDF_BROWSER: no browser ${BROWSER}`);
  }
  return starts(url, profile);
}

/** The browser whose user agent is `agent`: Chrome's also says Safari, after its own name. */
export function named(agent: string): string | undefined {
  return /Chrome|Firefox|Safari/u.exec(agent)?.[0].toLowerCase();
}
