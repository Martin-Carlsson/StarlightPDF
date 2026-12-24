// Moves the focus after something it was on left the page.

function first(...selectors: readonly string[]): HTMLElement | null {
  return (
    selectors.map((selector) => document.querySelector<HTMLElement>(selector)).find((found) => found !== null) ?? null
  );
}

/** What shows the page `id`. */
export function pageElement(id: string | null): HTMLElement | null {
  return document.querySelector(`[data-page="${id}"]`);
}

/** Focuses the page `id`, if it shows. */
export function focusPage(id: string): void {
  pageElement(id)?.focus();
}

/** Scrolls the tray of the page `id` into view, and there the page; with `focus` it gets that. */
export function reveal(id: string, focus: boolean): void {
  const page = pageElement(id);
  if (focus) {
    page?.focus({ preventScroll: true });
  }
  // After feel/motion.ts has seen where all was.
  requestAnimationFrame(() => {
    page?.closest("[data-file]")?.scrollIntoView({ block: "nearest" });
    page?.scrollIntoView({ block: "nearest", inline: "nearest" });
  });
}

function inTray(file: string | undefined, selector: string): string {
  return `[data-file="${file}"] ${selector}`;
}

/** What to focus once `key` may be gone: itself, else the menu of the file `into`, else of the first, else the key that adds files. */
export function stillThere(key: HTMLElement | undefined, into?: string): HTMLElement | null {
  return key?.isConnected ? key : first(inTray(into, ".tray-menu"), ".tray-menu", ".add-key");
}

/**
 * An attachment: what has the focus in the element keeps it when moved; once it goes, and nothing else took it, focuses the name of its tray,
 * else the first of `selectors` that is there. The page does not scroll: to a key of the console, which sticks to the top, it would go up there.
 */
export function keepFocus(...selectors: readonly string[]): (root: Element) => () => void {
  return (root) => {
    let last: Element | null = null;
    let file: string | undefined;
    function enter({ target }: Event): void {
      last = target instanceof Element ? target : null;
      file = target instanceof Element ? target.closest<HTMLElement>("[data-file]")?.dataset["file"] : undefined;
    }
    function leave({ target }: Event): void {
      // By then the observer has seen whether it was removed or moved.
      setTimeout(() => {
        // One that is hidden, as styles do before the console changes its keys, did not lose it to the user.
        if (last === target && target !== document.activeElement && last?.checkVisibility()) {
          last = null;
        }
      });
    }
    const observer = new MutationObserver((records) => {
      const { activeElement, body } = document;
      if (
        last instanceof HTMLElement &&
        last.isConnected &&
        activeElement === body &&
        records.some(({ addedNodes }) => [...addedNodes].some((node) => node.contains(last)))
      ) {
        last.focus({ preventScroll: true });
        return;
      }
      if (last && !last.isConnected) {
        last = null;
        setTimeout(() => {
          if (document.activeElement === document.body) {
            first(inTray(file, ".tray-name button"), ...selectors)?.focus({ preventScroll: true });
          }
        });
      }
    });
    observer.observe(root, { childList: true, subtree: true });
    root.addEventListener("focusin", enter);
    root.addEventListener("focusout", leave);
    return () => {
      observer.disconnect();
      root.removeEventListener("focusin", enter);
      root.removeEventListener("focusout", leave);
    };
  };
}
