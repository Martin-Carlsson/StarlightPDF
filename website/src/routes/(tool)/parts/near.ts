/** How far off screen something counts as near it. */
const MARGIN = "25%";

const watched = new WeakMap<Element, (near: boolean) => void>();
let observer: IntersectionObserver | undefined;

/** Tells `tell` when `element` comes near the screen and when it leaves, until the function given is called. */
export function whenNear(element: Element, tell: (near: boolean) => void): () => void {
  const shared =
    observer ??
    new IntersectionObserver(
      (entries) => {
        for (const { isIntersecting, target } of entries) {
          watched.get(target)?.(isIntersecting);
        }
      },
      { rootMargin: MARGIN },
    );
  observer = shared;
  watched.set(element, tell);
  shared.observe(element);
  return () => {
    watched.delete(element);
    shared.unobserve(element);
  };
}
