// Keeps a copy of the site in the browser once the tool's page asks for it (routes/(tool)/app/version.svelte.ts), so that
// it opens without a connection. With one, the site's newest version opens; its worker waits until the user asks for it
// or no page is open.
import { version } from "$app/env";
import { assets, immutable, prerendered } from "$app/manifest";
import { self } from "$app/service-worker";

const SITE = "site-";
const CACHE = `${SITE}${version}`;
/** For the host, which does not serve it. */
const HEADERS = "_headers";
/** Of files named by their content, so also those of an earlier version may be asked for. */
const IMMUTABLE = "/_app/immutable/";
/** Copied last, so that a copy that has it has all. */
const TOOL = "/";
/** In milliseconds: how long the site may take to answer for the tool before a copy does. */
const PATIENCE = 3000;
/** The library's module is built for its worker and for the page, the same: one copy is enough. */
const TWIN = /\/assets\/(?<name>.+)\.(?<hash>.{8})\.wasm$/u;

/** The path that the copy of `path` is kept as: of the library's module, the one that the tool loads. */
function kept(path: string): string {
  return path.replace(TWIN, "/workers/assets/$<name>-$<hash>.wasm");
}

/** Every file of the site; none with the dev server, which lists nothing built and is to show each change. */
const paths: ReadonlySet<string> = new Set(
  immutable.length === 0
    ? []
    : [...immutable, ...assets, ...prerendered].map(({ path }) => `/${path}`).filter((path) => path !== `/${HEADERS}`),
);

/** A copy of `path`, this version's if given its cache; none if the browser's storage fails, as the site may still do. */
async function copyOf(path: string, options: MultiCacheQueryOptions = {}): Promise<Response | undefined> {
  return await caches.match(path, options).catch(() => undefined);
}

/** The time of the version whose copy is `name`: SvelteKit's versions are times. */
function timeOf(name: string): number {
  return Number(name.replace(SITE, ""));
}

/** What the whole copies have of `path`, the newest first: an older page may not read what a newer one kept. */
async function copiesOf(path: string): Promise<Response[]> {
  const names = await caches.keys().catch((): string[] => []);
  const found = await Promise.all(
    names
      .toSorted((one, other) => timeOf(other) - timeOf(one))
      .map(async (cacheName) => (await copyOf(TOOL, { cacheName })) && (await copyOf(path, { cacheName }))),
  );
  return found.filter((copy) => copy !== undefined);
}

/** This version's copy of `path`. */
async function own(path: string): Promise<Response | undefined> {
  return await copyOf(path, { cacheName: CACHE });
}

/** Copies the site. What fails on the way leaves a copy without the tool, which the next try completes. */
async function fill(): Promise<void> {
  if (paths.size === 0 || (await own(TOOL))) {
    return;
  }
  const cache = await caches.open(CACHE);
  async function lacking(all: readonly string[]): Promise<string[]> {
    const held = new Set((await cache.keys()).map(({ url }) => new URL(url).pathname));
    return all.filter((path) => !held.has(path));
  }
  const wanted = [...new Set([...paths].map(kept))].filter((path) => path !== TOOL);
  // The browser may have some of it from the page.
  await cache.addAll(await lacking(wanted.filter((path) => path.startsWith(IMMUTABLE))));
  // Their names do not say of which version these are. But the tool does, and is asked for after them.
  const unnamed = wanted.filter((path) => !path.startsWith(IMMUTABLE));
  await cache.addAll(unnamed.map((path) => new Request(path, { cache: "no-cache" })));
  const tool = await fetch(TOOL, { cache: "no-cache" });
  const isOwn = tool.ok && (await tool.clone().text()).includes(JSON.stringify(version));
  if (!isOwn) {
    await Promise.all(unnamed.map(async (path) => cache.delete(path)));
  } else if ((await lacking(wanted)).length === 0) {
    await cache.put(TOOL, tool);
  }
}

let filling: Promise<void> | null = null;

/** Copies the site, once at a time; gives whether there is a copy, be it of an earlier version. */
async function keep(): Promise<boolean> {
  filling ??= fill().finally(() => {
    filling = null;
  });
  await filling.catch(() => undefined);
  return Boolean(await copyOf(TOOL));
}

/** The pages that were given files of a copy, by id. */
const fed = new Set<string>();

/** Deletes every copy, unless the site does not answer; gives what came of it for `page`, which may have used one. */
async function drop(page: string): Promise<"dropped" | "kept" | "none"> {
  if (!(await fetch(TOOL, { cache: "no-store" })).ok) {
    return "kept";
  }
  const names = await caches.keys();
  await Promise.all(names.map(async (name) => caches.delete(name)));
  return names.length > 0 || fed.has(page) ? "dropped" : "none";
}

/** Deletes the copies of earlier versions, once there is one of this and no page is open that may still load from them. */
async function tidy(): Promise<void> {
  const open = await self.clients.matchAll({ includeUncontrolled: true, type: "window" });
  if (open.length === 0 && (await own(TOOL))) {
    const names = await caches.keys();
    const earlier = names.filter((name) => timeOf(name) < Number(version));
    await Promise.all(earlier.map(async (name) => caches.delete(name)));
  }
}

/** What the site answers, else what the newest copy has. */
async function fresh(request: Request, path: string): Promise<Response> {
  try {
    return await fetch(request);
  } catch (error) {
    const [copy] = await copiesOf(path);
    if (copy) {
      return copy;
    }
    throw error;
  }
}

/** The newest copy of the tool that can be read, which says that it is one (static/heal.js). */
async function sound(): Promise<Response | undefined> {
  for (const copy of await copiesOf(TOOL)) {
    const text = await copy.text().catch(() => null);
    if (text !== null) {
      const headers = new Headers(copy.headers);
      // It is longer now.
      headers.delete("content-length");
      return new Response(text.replace("<html", "<html data-kept"), { headers });
    }
  }
  return undefined;
}

/** The tool as the site has it, else a copy; without one, whatever comes of asking the site. */
async function newest(request: Request): Promise<Response> {
  const asked = fetch(request);
  const late = new Promise<null>((done) => {
    setTimeout(done, PATIENCE, null);
  });
  const site = await Promise.race([asked.catch(() => null), late]);
  return site?.ok ? site : ((await sound()) ?? (await asked));
}

/** What is named by its content is the same in each version; the rest is as new as can be. */
async function answer({ clientId, request }: FetchEvent, path: string): Promise<Response> {
  if (path === TOOL) {
    return await newest(request);
  }
  const copy = path.startsWith(IMMUTABLE) ? await copyOf(kept(path)) : undefined;
  if (copy) {
    fed.add(clientId);
  }
  return copy ?? (await fresh(request, path));
}

/** The files that the system opened with another page of the site, until the tool takes them. */
let passed: readonly unknown[] = [];
let taken = Promise.withResolvers<void>();

/** Takes `files` for the tool, or gives it those there are. */
function pass(files: unknown): readonly unknown[] {
  if (Array.isArray(files)) {
    passed = [...passed, ...files];
    return [];
  }
  const given = passed;
  passed = [];
  taken.resolve();
  taken = Promise.withResolvers<void>();
  return given;
}

self.addEventListener("activate", (event) => {
  event.waitUntil(tidy().catch(() => undefined));
});

self.addEventListener("message", (event) => {
  const { data, ports, source } = event;
  const [port] = ports;
  if (data === "take over") {
    event.waitUntil(self.skipWaiting());
  } else if (data === "keep a copy") {
    event.waitUntil(keep().then((isKept) => port?.postMessage({ kept: isKept, version })));
  } else if (data === "drop the copy") {
    event.waitUntil(
      drop(source instanceof Client ? source.id : "")
        .catch(() => "kept")
        .then((what) => port?.postMessage(what)),
    );
  } else {
    port?.postMessage(pass(data));
    // The browser may stop a worker that waits for nothing.
    event.waitUntil(passed.length > 0 ? taken.promise : Promise.resolve());
  }
});

self.addEventListener("fetch", (event) => {
  const { request } = event;
  const { origin, pathname } = new URL(request.url);
  if (request.method !== "GET" || origin !== self.location.origin) {
    return;
  }
  if (request.mode === "navigate") {
    event.waitUntil(tidy().catch(() => undefined));
  }
  if (paths.has(pathname) || pathname.startsWith(IMMUTABLE)) {
    event.respondWith(answer(event, pathname));
  }
});
