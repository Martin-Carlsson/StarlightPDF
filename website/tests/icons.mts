// Draws the icons of the app (static/icons) from the logo. Run it once that changes: node website/tests/icons.mts
import { readFile, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { evaluate, withPage } from "./library.mts";

const LOGO = resolve(import.meta.dirname, "..", "..", "assets", "logo.svg");
const ICONS = resolve(import.meta.dirname, "..", "static", "icons");
/** As background_color of static/manifest.webmanifest. */
const GROUND = "#f5f2eb";
/** The logo's share of the width; on a maskable icon all of it is in the safe zone, a circle of 80 % (Web App Manifest, icon masks). */
const DRAWN = [
  { ground: "transparent", name: "icon-192.png", share: 1, size: 192 },
  { ground: "transparent", name: "icon-512.png", share: 1, size: 512 },
  { ground: GROUND, name: "maskable-512.png", share: 0.6, size: 512 },
  { ground: GROUND, name: "apple-touch-180.png", share: 0.75, size: 180 },
];

const logo = await readFile(LOGO, "utf8");
await withPage("about:blank", async (page) => {
  for (const { ground, name, share, size } of DRAWN) {
    const drawn = await evaluate(
      page,
      `(async () => {
  const logo = new Image();
  logo.src = URL.createObjectURL(new Blob([${JSON.stringify(logo)}], { type: "image/svg+xml" }));
  await logo.decode();
  const canvas = new OffscreenCanvas(${size}, ${size});
  const context = canvas.getContext("2d");
  context.fillStyle = "${ground}";
  context.fillRect(0, 0, ${size}, ${size});
  const [from, width] = [${(size * (1 - share)) / 2}, ${size * share}];
  context.drawImage(logo, from, from, width, width);
  return new Uint8Array(await (await canvas.convertToBlob()).arrayBuffer()).toBase64();
})()`,
    );
    await writeFile(join(ICONS, name), Uint8Array.fromBase64(String(drawn)));
  }
});
