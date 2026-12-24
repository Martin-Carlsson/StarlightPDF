/** What is not empty space: what can be pressed or dragged, and what opens over the page. */
const FULL = [
  "a",
  "button",
  "input",
  "label",
  "[role]:not([data-pages])",
  "[data-page]",
  "[data-slot=scroll-area-scrollbar]",
  "[data-slot$=backdrop]",
  ".console",
  ".tray-grip",
].join();

/** Whether `target` is where nothing is, on which a press clears the selection or starts a box. */
export function isEmpty(target: EventTarget | null): boolean {
  return target instanceof Element && target.closest(FULL) === null;
}
