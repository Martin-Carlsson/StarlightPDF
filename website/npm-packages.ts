import { isCSSRequest, type Plugin, type Rolldown } from "vite";

/** A module's npm package directory: its path to the last node_modules and the package name after it. */
const PACKAGE = /^.*\/node_modules\/(?:@[^/]+\/)?[^/]+/u;
/** The id prefix of modules no package file holds, the package whose code they are, and the package it resolves from. */
const ORIGINS: readonly (readonly [prefix: string, name: string, from?: string])[] = [
  [path(".svelte-kit/"), "@sveltejs/kit"],
  ["\0vite/", "vite"],
  ["\0rolldown/", "rolldown", "vite"],
];
/** A stylesheet's quoted `@import`. */
const CSS_IMPORT = /@import\s+["'](?<specifier>[^"']+)["']/gu;

/** Whether `id` is a stylesheet whose CSS Vite serves though its JavaScript is empty; one with a query, when served, is listed through a module with code. */
function stylesheet(id: string): boolean {
  return !id.includes("?") && isCSSRequest(id);
}

function serve(served: Set<string>, id: string): void {
  const [directory] = PACKAGE.exec(id) ?? [];
  if (directory !== undefined) {
    served.add(directory);
  }
}

/** The origin of `id`, a module of no package file; fails if it has none. */
function origin(context: Rolldown.PluginContext, id: string): (typeof ORIGINS)[number] {
  const found = ORIGINS.find(([prefix]) => id.startsWith(prefix));
  if (found === undefined) {
    context.error(`${JSON.stringify(id)} is served but of no known package`);
  }
  return found;
}

/** Adds to `served` the package of each module `bundle` serves code of, but those starting with an `own` prefix. */
async function serveBundled(
  context: Rolldown.PluginContext,
  bundle: Rolldown.OutputBundle,
  own: readonly string[],
  served: Set<string>,
): Promise<void> {
  const bundled = Object.values(bundle)
    .filter((file) => file.type === "chunk")
    .flatMap((chunk) => Object.entries(chunk.modules))
    .filter(
      ([id, { renderedLength }]) =>
        (renderedLength > 0 || stylesheet(id)) && !own.some((prefix) => id.startsWith(prefix)),
    )
    .map(([id]) => id);
  for (const id of bundled) {
    serve(served, id);
  }
  const origins = new Set(bundled.filter((id) => !PACKAGE.test(id)).map((id) => origin(context, id)));
  await Promise.all(
    [...origins].map(async ([, name, from]) => {
      let importer: string | undefined;
      if (from !== undefined) {
        importer = (await context.resolve(from))?.id;
      }
      const resolved = await context.resolve(name, importer);
      if (resolved === null) {
        context.error(`${name} does not resolve`);
      }
      serve(served, resolved.id);
    }),
  );
}

/**
 * Plugins that write to `list` the directory of each npm package with code in the client build, its workers included,
 * one a line; the modules whose ids start with an `own` prefix are the site's own.
 */
export function listNpmPackages(
  list: string,
  own: readonly string[],
): { readonly client: Plugin; readonly worker: () => Plugin[] } {
  const served = new Set<string>();
  return {
    client: {
      name: "list-npm-packages",
      enforce: "pre",
      // The dev server builds nothing and would leave the list empty.
      apply: "build",
      applyToEnvironment: (environment) => environment.name === "client",
      // An empty list, which the notices check rejects, until the build completes.
      async buildStart() {
        await this.fs.writeFile(list, "");
      },
      // The stylesheets a module imports, which Tailwind (after this) inlines, so they never become modules.
      async transform(code, id) {
        const specifiers = [...code.matchAll(CSS_IMPORT)].flatMap(({ groups }) => Object.values(groups ?? {}));
        const imports = await Promise.all(specifiers.map((specifier) => this.resolve(specifier, id)));
        for (const resolved of imports) {
          if (resolved) {
            serve(served, resolved.id);
          }
        }
      },
      async generateBundle(_, bundle) {
        await serveBundled(this, bundle, own, served);
      },
      async writeBundle() {
        await this.fs.writeFile(
          list,
          [...served]
            .toSorted((a, b) => a.localeCompare(b, "en"))
            .map((directory) => `${directory}\n`)
            .join(""),
        );
      },
    },
    worker: () => [
      {
        name: "list-npm-packages",
        generateBundle(_, bundle) {
          return serveBundled(this, bundle, own, served);
        },
      },
    ],
  };
}

/** The path of `relative` to this file. */
export function path(relative: string): string {
  return decodeURIComponent(new URL(relative, import.meta.url).pathname);
}
