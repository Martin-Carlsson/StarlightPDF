// The copy of the site that the browser keeps (src/service-worker), and one newer than the page, which waits for the user.
import { version as here } from "$app/env";
import { ask } from "../../../service.ts";
import { desk } from "../desk/desk.svelte.ts";
import { keeper } from "../desk/keep.svelte.ts";
import { loadLibrary } from "../library.ts";

/** What a service worker says once it has tried to copy the site. */
interface Answer {
  /** Whether there is a copy, be it of an earlier version. */
  readonly kept: boolean;
  /** The worker's own. */
  readonly version: string;
}

/** Waits until the page has little to do; Safari cannot tell. */
async function idle(): Promise<void> {
  await new Promise<void>((done) => {
    if ("requestIdleCallback" in globalThis) {
      requestIdleCallback(() => done());
    } else {
      done();
    }
  });
}

class Version {
  /** Whether the page opens without a connection. */
  offline = $state(false);
  /** Whether a newer version is there. */
  waits = $state(false);
  #registration: ServiceWorkerRegistration | null = null;

  async start(): Promise<void> {
    if (!("serviceWorker" in navigator)) {
      return;
    }
    // The largest file: once the browser has it, it is not loaded again for the copy.
    try {
      await loadLibrary();
    } catch {
      // For static/heal.js, which may come later.
      document.documentElement.toggleAttribute("data-failed", true);
      dispatchEvent(new Event("starlightpdf:failed"));
      return;
    }
    // SvelteKit registers it; if that fails, this waits for good.
    const registration = await navigator.serviceWorker.ready;
    this.#registration = registration;
    await idle();
    registration.addEventListener("updatefound", () => this.#look(registration));
    await this.#look(registration);
  }

  async #look(registration: ServiceWorkerRegistration): Promise<void> {
    const { active, installing, waiting } = registration;
    installing?.addEventListener("statechange", () => this.#look(registration), { once: true });
    const newest = waiting ?? active;
    if (installing || !newest) {
      return;
    }
    const { kept, version: its } = await ask<Answer>(newest, "keep a copy");
    this.offline = kept;
    // Times. The page may have come from the site, so be as new, or from a copy, so be older than the active one.
    if (Number(its) > Number(here) && !this.waits) {
      this.waits = true;
      desk.note = "New version ready";
    }
  }

  /** Loads the page again, in the newer version. The browser asks first if files would be lost. */
  async reload(): Promise<void> {
    await keeper.written();
    const waiting = this.#registration?.waiting;
    if (waiting) {
      const taken = Promise.withResolvers<void>();
      // It takes over, or one newer still has come.
      waiting.addEventListener("statechange", () => taken.resolve(), { once: true });
      waiting.postMessage("take over");
      await taken.promise;
    }
    location.reload();
  }
}

// One for the page, as the desk.
export const version = new Version();
