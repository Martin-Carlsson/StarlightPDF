// Finds Google Chrome and the switches the tests start it with; imports nothing of the package.
import { existsSync } from "node:fs";
import { join } from "node:path";

/** Chrome's switches: headless, and no network or prompts of its own; no sandbox of its own, which cannot start inside the checks' network sandbox. */
export const SWITCHES = [
  "--headless=new",
  "--no-sandbox",
  "--no-first-run",
  "--no-default-browser-check",
  "--disable-background-networking",
  "--disable-component-update",
  "--disable-default-apps",
  "--disable-extensions",
  "--disable-sync",
  "--use-mock-keychain",
];

/** Google Chrome: `CHROME`, else where it installs on Linux, macOS or Windows. */
export function chrome(): string {
  const env = process.env;
  const found = [
    env["CHROME"],
    "/usr/bin/google-chrome",
    "/usr/bin/google-chrome-stable",
    "/opt/google/chrome/chrome",
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    ...[env["PROGRAMFILES"], env["PROGRAMFILES(X86)"], env["LOCALAPPDATA"]].map((base) =>
      base === undefined ? undefined : join(base, "Google", "Chrome", "Application", "chrome.exe"),
    ),
  ].find((path) => path !== undefined && existsSync(path));
  if (found === undefined) {
    throw new Error("Google Chrome not found; set CHROME to its executable");
  }
  return found;
}
