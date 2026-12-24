// Takes the files that the system opens with the app.
import { goto } from "$app/navigation";
import { type Launched, passedOn, passOn, readLaunched } from "../../../launch.ts";
import { desk } from "../desk/desk.svelte.ts";
import { counted } from "../desk/names.ts";
import { loadLibrary, plainly } from "../library.ts";
import { takeIn } from "../parts/aim.ts";

/** Whether this tab has taken files so. */
const TAKEN = "starlightpdf:launched";
const HERE = { replace: true, shallow: true } as const;

/** Those that are not on the desk yet, as the library is not there. */
const waiting = new Set<Promise<readonly Launched[]>>();

async function add(launched: Promise<readonly Launched[]>): Promise<void> {
  waiting.add(launched);
  const found = await launched;
  try {
    await loadLibrary();
    waiting.delete(launched);
  } catch {
    // Each file tells of it, unless the page is loaded again.
  }
  for (const one of found) {
    if (!(one instanceof File)) {
      desk.turnAway([one.name], plainly(one.error));
    }
  }
  const files = found.filter((one) => one instanceof File);
  if (files.length > 0) {
    takeIn(files);
  }
}

/** Passes those that wait on to the page as it is loaded again. */
async function keep(): Promise<void> {
  const launched = (await Promise.all(waiting)).flat();
  if (launched.length > 0) {
    await goto(await passOn(launched), HERE);
  }
}

/** Whether Chrome gives again what this tab has taken, as it does once a page is loaded again. */
function isAgain(): boolean {
  const [navigation] = performance.getEntriesByType("navigation");
  try {
    if (navigation instanceof PerformanceNavigationTiming && navigation.type === "reload") {
      return sessionStorage.getItem(TAKEN) !== null;
    }
    sessionStorage.removeItem(TAKEN);
  } catch {
    // Site data is blocked.
  }
  return false;
}

function noteTaken(): void {
  try {
    sessionStorage.setItem(TAKEN, "");
  } catch {
    // Site data is blocked: then nothing is remembered either.
  }
}

export async function takeLaunched(): Promise<void> {
  // From static/heal.js, which waits for what is put in its list.
  addEventListener("starlightpdf:reloads", (event) => {
    (event as CustomEvent<Promise<void>[]>).detail.push(keep());
  });
  let ignores = isAgain();
  globalThis.launchQueue?.setConsumer(({ files }) => {
    if (!ignores && files.length > 0) {
      noteTaken();
      add(readLaunched(files));
    }
  });
  ignores = false;
  const passed = passedOn();
  add(passed.then((given) => given.launched));
  const { launched, lost } = await passed;
  if (launched.length + lost > 0) {
    await goto("/", HERE);
  }
  if (lost > 0) {
    desk.refuse(`${counted(lost, "file")} not opened`, "The browser lost them on the way. Open them again.");
  }
}
