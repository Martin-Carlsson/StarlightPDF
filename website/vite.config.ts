import { rmSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import adapter from "@sveltejs/adapter-static";
import { sveltekit } from "@sveltejs/kit/vite";
import tailwindcss from "@tailwindcss/vite";
import { createLogger, defineConfig, type Rolldown } from "vite";

const logger = createLogger();
const NPM_PACKAGES = fileURLToPath(new URL("../target/website/npm-packages.txt", import.meta.url));
/** A module's npm package directory: its path to the last node_modules and the package name after it. */
const PACKAGE = /^.*\/node_modules\/(?:@[^/]+\/)?[^/]+/u;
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

/** Adds the package of each module `bundle` renders code of. */
function serveRendered(bundle: Rolldown.OutputBundle): void {
  for (const file of Object.values(bundle)) {
    if (file.type === "chunk") {
      for (const [id, { renderedLength }] of Object.entries(file.modules)) {
        if (renderedLength > 0) {
          serve(id);
        }
      }
    }
  }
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
      buildStart() {
        served.clear();
        rmSync(NPM_PACKAGES, { force: true });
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
      generateBundle(_, bundle) {
        serveRendered(bundle);
      },
      writeBundle() {
        writeFileSync(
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
      starlightpdf: decodeURIComponent(
        new URL("../target/website/package/without-rendering/index.js", import.meta.url).pathname,
      ),
    },
  },
  // The library imports node:fs/promises only where it runs in Node.js, never in a browser.
  build: { rolldownOptions: { external: ["node:fs/promises"] } },
  worker: {
    format: "es",
    plugins: () => [{ name: "list-npm-packages", generateBundle: (_, bundle) => serveRendered(bundle) }],
    rolldownOptions: { external: ["node:fs/promises"] },
  },
});
