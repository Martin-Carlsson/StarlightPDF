// Whether the page can be used yet: the library loads after it, and what was remembered comes back after that.
import { keeper } from "../desk/keep.svelte.ts";
import { loadLibrary } from "../library.ts";
import { TOOLS } from "../tools.ts";

/** In milliseconds: when the panels load in a browser that does not tell when it is idle. */
const LATER = 2000;

/** Loads the panels, so that they open without a connection too. */
async function loadPanels(): Promise<void> {
  // One that fails is tried again when it is opened.
  await Promise.allSettled(TOOLS.map(async (tool) => tool.surface === "popover" && tool.load()));
}

class Ready {
  /** Whether it is tried again. */
  trying = $state(false);
  #library: "failed" | "loading" | "there" = $state("loading");

  readonly state: "failed" | "loading" | "ready" = $derived.by(() => {
    if (this.#library === "there") {
      return keeper.state === "starting" ? "loading" : "ready";
    }
    return this.#library;
  });

  /** Why the library did not load. */
  failure = $state("");

  /** Why nothing can be done yet; null if it can. */
  readonly why: string | null = $derived({ failed: this.failure, loading: "Loading", ready: null }[this.state]);

  async start(): Promise<void> {
    try {
      await loadLibrary();
      this.#library = "there";
    } catch (error) {
      this.failure = error instanceof Error ? error.message : "";
      this.#library = "failed";
      return;
    }
    if ("requestIdleCallback" in globalThis) {
      requestIdleCallback(loadPanels);
    } else {
      setTimeout(loadPanels, LATER);
    }
  }

  /** Loads the page again, as a module that failed is not run twice; but not without a connection, which would lose it. */
  async again(): Promise<void> {
    this.trying = true;
    const found = await fetch(location.href, { cache: "no-store" }).catch(() => null);
    if (found?.ok) {
      location.reload();
      return;
    }
    this.failure = "Still no connection.";
    this.trying = false;
  }
}

// One for the page, as the desk.
export const ready = new Ready();
