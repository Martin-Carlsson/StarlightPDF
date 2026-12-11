import adapter from "@sveltejs/adapter-static";
import { sveltekit } from "@sveltejs/kit/vite";
import tailwindcss from "@tailwindcss/vite";
import { createLogger, defineConfig } from "vite";

const logger = createLogger();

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
  worker: { format: "es", rolldownOptions: { external: ["node:fs/promises"] } },
});
