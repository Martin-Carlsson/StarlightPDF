import adapter from "@sveltejs/adapter-static";
import { sveltekit } from "@sveltejs/kit/vite";
import tailwindcss from "@tailwindcss/vite";
import { createLogger, defineConfig, type Rolldown } from "vite";

const logger = createLogger();
/** The path of `relative` to this file. */
function path(relative: string): string {
  return decodeURIComponent(new URL(relative, import.meta.url).pathname);
}

const NPM_PACKAGES = path("../target/website/npm-packages.txt");
/** A module's npm package directory: its path to the last node_modules and the package name after it. */
const PACKAGE = /^.*\/node_modules\/(?:@[^/]+\/)?[^/]+/u;
/** The site's own code: its sources and the library. */
const OWN = [path("src/"), path("../target/website/package/without-rendering/")];
/** The id prefix of modules no package file holds, the package whose code they are, and the package it resolves from. */
const ORIGINS: readonly (readonly [prefix: string, name: string, from?: string])[] = [
  [path(".svelte-kit/"), "@sveltejs/kit"],
  ["\0vite/", "vite"],
  ["\0rolldown/", "rolldown", "vite"],
];
/** A stylesheet's quoted `@import`. */
const CSS_IMPORT = /@import\s+["'](?<specifier>[^"']+)["']/gu;
/** The directories of the npm packages with code in the client build, its workers included. */
const served = new Set<string>();

function serve(id: string): void {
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

/** Adds the package of each module `bundle` renders code of, but the site's own. */
async function serveRendered(context: Rolldown.PluginContext, bundle: Rolldown.OutputBundle): Promise<void> {
  const rendered = Object.values(bundle)
    .filter((file) => file.type === "chunk")
    .flatMap((chunk) => Object.entries(chunk.modules))
    .filter(([id, { renderedLength }]) => renderedLength > 0 && !OWN.some((own) => id.startsWith(own)))
    .map(([id]) => id);
  for (const id of rendered) {
    serve(id);
  }
  const origins = new Set(rendered.filter((id) => !PACKAGE.test(id)).map((id) => origin(context, id)));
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
      serve(resolved.id);
    }),
  );
}

export default defineConfig({
  // A warning fails the build.
  customLogger: {
    ...logger,
    warn(message) {
      throw new Error(message);
    },
    warnOnce(message) {
      throw new Error(message);
    },
  },
  plugins: [
    // Lists the npm packages the site serves, for its notices; the server build's code is not served.
    {
      name: "list-npm-packages",
      enforce: "pre",
      applyToEnvironment: (environment) => environment.name === "client",
      // An empty list, which the notices check rejects, until the build completes.
      async buildStart() {
        served.clear();
        await this.fs.writeFile(NPM_PACKAGES, "");
      },
      // Each stylesheet and those it imports, which Tailwind (after this) inlines, so they never become modules.
      transform: {
        filter: { id: /\.css(?:$|\?)/u },
        async handler(code, id) {
          serve(id);
          const specifiers = [...code.matchAll(CSS_IMPORT)].flatMap(({ groups }) => Object.values(groups ?? {}));
          const imports = await Promise.all(specifiers.map((specifier) => this.resolve(specifier, id)));
          for (const resolved of imports) {
            if (resolved) {
              serve(resolved.id);
            }
          }
        },
      },
      async generateBundle(_, bundle) {
        await serveRendered(this, bundle);
      },
      async writeBundle() {
        await this.fs.writeFile(
          NPM_PACKAGES,
          [...served]
            .toSorted((a, b) => a.localeCompare(b, "en"))
            .map((directory) => `${directory}\n`)
            .join(""),
        );
      },
    },
    tailwindcss(),
    sveltekit({
      adapter: adapter({ fallback: "404.html" }),
      compilerOptions: { experimental: { async: true } },
      // Prerendered pages carry it as a <meta>, with hashes of SvelteKit's inline scripts; static/_headers sets the rest.
      csp: {
        mode: "hash",
        directives: {
          "default-src": ["none"],
          "base-uri": ["none"],
          "connect-src": ["self"],
          "form-action": ["none"],
          "img-src": ["self"],
          "script-src": ["self", "wasm-unsafe-eval"],
          "style-src": ["self"],
          // The style attribute of SvelteKit's route announcer (root.svelte).
          "style-src-attr": ["unsafe-hashes", "sha256-S8qMpvofolR8Mpjy4kQvEm7m1q8clzU4dfDH0AmvZjo="],
          "worker-src": ["self"],
        },
      },
      // Runes mode for the site's own components; dependencies keep theirs.
      dynamicCompileOptions({ filename }) {
        if (filename.includes("/node_modules/")) {
          return;
        }
        return { runes: true };
      },
      experimental: { forkPreloads: true },
    }),
  ],
  // The library without rendering, built by ci/wasm-package.sh; "paths" in tsconfig.json names it for types.
  resolve: {
    alias: {
      starlightpdf: path("../target/website/package/without-rendering/index.js"),
    },
  },
  // The library imports node:fs/promises only where it runs in Node.js, never in a browser.
  build: { rolldownOptions: { external: ["node:fs/promises"] } },
  worker: {
    format: "es",
    plugins: () => [
      {
        name: "list-npm-packages",
        generateBundle(_, bundle) {
          return serveRendered(this, bundle);
        },
      },
    ],
    rolldownOptions: { external: ["node:fs/promises"] },
  },
});
