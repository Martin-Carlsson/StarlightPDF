// Loads the page again without the browser's copy of the site, once, if what the page needs does not load: then the copy
// is damaged (src/service-worker).

let isAsked = false;
let reloads = false;

/** Whether this page is of the copy, as the service worker says. */
const isCopy = "kept" in document.documentElement.dataset;

/** Has the copy dropped; if there was one, loads the page again, unless `isLoaded`: there may be files to lose. */
function heal(isLoaded) {
  reloads ||= !isLoaded;
  if (isAsked) {
    return;
  }
  isAsked = true;
  const { port1, port2 } = new MessageChannel();
  port1.addEventListener("message", async ({ data }) => {
    // Another page may have had it dropped since this one was loaded. One of the site is not loaded again without end.
    if (reloads && (data === "dropped" || (data === "none" && isCopy))) {
      // What the page has to do before (routes/(tool)/app/launch.ts).
      const last = [];
      dispatchEvent(new CustomEvent("starlightpdf:reloads", { detail: last }));
      await Promise.allSettled(last);
      location.reload();
    } else {
      // What fails later asks again.
      isAsked = false;
    }
  });
  port1.start();
  navigator.serviceWorker?.controller?.postMessage("drop the copy", [port2]);
}

if (location.pathname === "/") {
  // Of the library, and of what comes later. Elsewhere that is of the site, not of a copy: it may have a new version.
  addEventListener("starlightpdf:failed", () => heal(false));
  if ("failed" in document.documentElement.dataset) {
    heal(false);
  }
  addEventListener("vite:preloadError", () => heal("starlightpdf" in globalThis));
}
const scripts = document.querySelectorAll("link[rel=modulepreload]");
if (scripts.length === 0) {
  // SvelteKit gave up before this ran, and put its page for errors in the place of all.
  heal(false);
}
// What failed before this ran fails again; the rest is not loaded twice. It may be a panel's, of a page that works.
for (const { href } of scripts) {
  import(href).catch(() => heal("starlightpdf" in globalThis));
}
for (const link of document.querySelectorAll("link[rel=stylesheet]")) {
  if (!link.sheet) {
    // It failed, or is still to come: the page may have added it. In Chrome a failed one has a sheet too.
    const again = link.cloneNode();
    again.addEventListener("error", () => heal(false));
    link.after(again);
  }
}
