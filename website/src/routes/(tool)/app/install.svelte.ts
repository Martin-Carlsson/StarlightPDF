// The browser's offer to install the site as an app, which only some browsers make.

/** Not in TypeScript's library, as it is no standard. */
interface Offer extends Event {
  readonly prompt: () => Promise<unknown>;
}

function isOffer(event: Event): event is Offer {
  return "prompt" in event;
}

class Install {
  /** Whether this is the app. */
  installed = $state(false);
  #offer: Offer | null = $state.raw(null);
  readonly offered: boolean = $derived(this.#offer !== null);

  /** Gives what ends it. */
  start(): () => void {
    this.installed = matchMedia("(display-mode: standalone)").matches;
    const over = new AbortController();
    const { signal } = over;
    addEventListener(
      "beforeinstallprompt",
      (event) => {
        if (isOffer(event)) {
          // The key is there instead of the browser's own banner.
          event.preventDefault();
          this.#offer = event;
        }
      },
      { signal },
    );
    addEventListener(
      "appinstalled",
      () => {
        this.#offer = null;
        this.installed = true;
      },
      { signal },
    );
    return () => over.abort();
  }

  /** Has the browser ask. An offer is good for once: the browser makes another if it is declined. */
  async ask(): Promise<void> {
    const offer = this.#offer;
    this.#offer = null;
    await offer?.prompt();
  }
}

// One for the page.
export const install = new Install();
