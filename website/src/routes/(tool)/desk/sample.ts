// A small PDF to try the tool with.
import type { Job } from "../job.svelte.ts";
import { loadLibrary, saveDocument } from "../library.ts";

/** Of a page in points: ISO 216 A5. */
const PAGE = { height: 595, width: 420 };
/** Pixels per point. */
const SCALE = 2;
const SHAPES = 14;
const TURN = 2 * Math.PI;
/** The angle between leaves of a plant, which never lines up. */
const GOLDEN = 2.4;
const COLOURS = [
  ["#f6c445", "#d9480f"],
  ["#8ecae6", "#1d4e89"],
  ["#b7e4c7", "#2d6a4f"],
  ["#f4acb7", "#9d4edd"],
  ["#ffd6a5", "#bc4749"],
  ["#cdb4db", "#3a0ca3"],
] as const;

/** Of the last page, line by line: something to find, highlight and redact. */
const TEXT = [
  "O Romeo, Romeo, wherefore art thou Romeo?",
  "Deny thy father and refuse thy name.",
  "Or if thou wilt not, be but sworn my love",
  "And I’ll no longer be a Capulet.",
  "‘Tis but thy name that is my enemy:",
  "Thou art thyself, though not a Montague.",
  "What’s Montague? It is nor hand nor foot",
  "Nor arm nor face nor any other part",
  "Belonging to a man. O be some other name.",
  "What’s in a name? That which we call a rose",
  "By any other name would smell as sweet;",
  "So Romeo would, were he not Romeo call’d,",
  "Retain that dear perfection which he owes",
  "Without that title. Romeo, doff thy name,",
  "And for that name, which is no part of thee,",
  "Take all myself.",
];
/** In points, how that is set; the longest line is 318 wide. */
const SET = { font: "Times-Roman", fontSize: 17, lineHeight: 26, x: 48, y: 88 };

/** A page of dots in a spiral with its number, as a PNG. */
function draw(number: number, [ground, ink]: readonly [string, string]): Blob {
  const canvas = document.createElement("canvas");
  canvas.width = PAGE.width * SCALE;
  canvas.height = PAGE.height * SCALE;
  const context = canvas.getContext("2d");
  if (context) {
    const { height, width } = canvas;
    context.fillStyle = ground;
    context.fillRect(0, 0, width, height);
    context.fillStyle = ink;
    for (let shape = 1; shape <= SHAPES * number; shape += 1) {
      const reach = (Math.sqrt(shape / (SHAPES * number)) * width) / 2.4;
      const angle = shape * GOLDEN;
      const [x, y] = [width / 2 + reach * Math.cos(angle), height * 0.42 + reach * Math.sin(angle)];
      context.beginPath();
      context.arc(x, y, width / (18 + 4 * number), 0, TURN);
      context.fill();
    }
    context.font = `700 ${width / 6}px sans-serif`;
    context.textAlign = "center";
    context.fillText(String(number), width / 2, height * 0.93);
  }
  // Not `toBlob`, nor an OffscreenCanvas: on a busy page Chrome takes seconds for each image.
  const url = canvas.toDataURL();
  return new Blob([Uint8Array.fromBase64(url.slice(url.indexOf(",") + 1))], { type: "image/png" });
}

export async function makeSample(job: Job): Promise<File> {
  const { Document, Source } = await loadLibrary();
  const pdf = await Document.create();
  try {
    for (const [index, colours] of COLOURS.entries()) {
      job.step(index, COLOURS.length + 1);
      const page = await pdf.insertBlankPage(PAGE);
      await page.drawImage(await Source.fromBlob(draw(index + 1, colours)), null, null, { ...PAGE, x: 0, y: 0 });
    }
    job.step(COLOURS.length, COLOURS.length + 1);
    await (await pdf.insertBlankPage(PAGE)).drawText(null, { ...SET, text: TEXT.join("\n") });
    await pdf.setInfoDictionary({ title: "Sample" });
    return new File([await saveDocument(pdf, null, { optimizations: ["CompressStreams"] })], "sample.pdf", {
      type: "application/pdf",
    });
  } finally {
    await pdf.close();
  }
}
