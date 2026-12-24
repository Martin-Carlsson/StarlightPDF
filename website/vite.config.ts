import adapter from "@sveltejs/adapter-static";
import { sveltekit } from "@sveltejs/kit/vite";
import tailwindcss from "@tailwindcss/vite";
import { createLogger, defineConfig, type Plugin } from "vite";
import { listNpmPackages, path } from "./npm-packages.ts";

const logger = createLogger();
// Lists the npm packages the site serves, for its notices; the server build's code is not served.
const npm = listNpmPackages(path("../target/website/npm-packages.txt"), [
  // The site's own code: its sources and the library.
  path("src/"),
  path("../target/website/package/"),
]);

// The pages' load reads src/docs on the server alone, whose changes Vite does not take to the browser.
const reloadDocs: Plugin = {
  name: "reload-docs",
  apply: "serve",
  hotUpdate({ file, modules, server }) {
    // Vite gives both as normalized paths, with forward slashes on Windows too.
    const docs = `${this.environment.config.root}/src/docs/`;
    if (this.environment.name === "ssr" && modules.length > 0 && file.startsWith(docs)) {
      server.environments.client.hot.send({ type: "full-reload" });
    }
  },
};

// Sends every page and script the headers static/_headers gives / and its worker.
const isolate: Plugin = {
  name: "isolate",
  configureServer({ middlewares }) {
    middlewares.use((_, response, next) => {
      response.setHeader("Cross-Origin-Opener-Policy", "same-origin");
      response.setHeader("Cross-Origin-Embedder-Policy", "require-corp");
      next();
    });
  },
};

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
    reloadDocs,
    isolate,
    npm.client,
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
          "img-src": ["self", "blob:"],
          "manifest-src": ["self"],
          // The inline script of app.html, which puts the saved colour scheme on <html> before the first paint.
          "script-src": ["self", "wasm-unsafe-eval", "sha256-Hw3wXuvvib2FxGi09t4yw/tFqDkd/nxR97Le5LzK+eg="],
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
  // The library, built by ci/wasm-package.sh; "paths" in tsconfig.json names it for types.
  resolve: {
    alias: {
      starlightpdf: path("../target/website/package/index.js"),
    },
  },
  // The library imports node:fs/promises only where it runs in Node.js, never in a browser.
  build: { rolldownOptions: { external: ["node:fs/promises"] } },
  worker: {
    format: "es",
    plugins: npm.worker,
    rolldownOptions: { external: ["node:fs/promises"] },
  },
  // The dev server serves the library's WebAssembly module from outside the site.
  server: { fs: { allow: [path("../target/website/package/")] } },
});
