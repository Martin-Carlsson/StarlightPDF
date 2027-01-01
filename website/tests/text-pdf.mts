// PDFs of text for the tests of Find, whose text and places follow from how they are made, and its panel.
import type { ToolPage } from "./tool.mts";

const FIND = "Find in all files";
/** What the panel says it found. */
const FOUND = 'document.querySelector("[role=dialog] [data-slot=command-status]")?.textContent.trim() ?? null';
/** Page script: the words of each page of `pdf`, sorted. */
const WORDS = `const pages = [];
for (let index = 0; index < await pdf.pageCount(); index += 1) {
  const words = await Array.fromAsync((await pdf.page({ index })).blocks({ unit: "Word" }));
  pages.push(words.map(({ text }) => text).sort());
}
return pages;`;

/** A line of text, where it starts in user space, its angle in degrees and its size in points, 10 if not given. */
type Line = readonly [text: string, x: number, y: number, angle?: number, size?: number];

interface Sheet {
  /** More entries of its page. */
  readonly entries?: string;
  readonly lines: readonly Line[];
}

/** What a character code of the font H reads as (9.10.3): codes from A on, and the digits as they are. */
const READS = [
  // From left to right, a Hebrew word that reads the other way: shin, lamed, vav, final mem.
  ["05DD", "05D5", "05DC", "05E9"],
  // An fi ligature, a soft hyphen, n and d.
  ["FB01", "00AD", "006E", "0064"],
  // Hindi for girl: the last is a vowel sign, the second has a dot below.
  ["0932", "0921093C", "0915", "0940"],
].flat();
const [CODE_A, CODE_0, DIGITS] = [0x41, 0x30, 10];
/** What a line starts with that is not in Helvetica with WinAnsiEncoding, and the font it is in. */
const FONTS: Readonly<Record<string, string>> = { "!": "T", "%": "D", "&": "J", "^": "U", "~": "H" };

function stream(content: string): string {
  return `<< /Length ${content.length} >>\nstream\n${content}\nendstream`;
}

function hexOf(code: number): string {
  return code.toString(16).padStart(2, "0");
}

function lineOf([text, x, y, angle = 0, size = 10]: Line): string {
  const font = FONTS[text[0] ?? ""];
  const shown = font === undefined ? `(${text})` : font === "H" ? `(${text.slice(1)})` : `<${text.slice(1)}>`;
  const [cos, sin] = [Math.cos((angle * Math.PI) / 180), Math.sin((angle * Math.PI) / 180)].map((one) =>
    one.toFixed(6),
  );
  return `BT /${font ?? "F"} ${size} Tf ${cos} ${sin} ${-Number(sin)} ${cos} ${x} ${y} Tm ${shown === "<>" ? "" : `${shown} Tj `}ET`;
}

/**
 * A PDF with `pages` of lines (ISO 32000-2:2020, 7.5 and 9.6.2.2) and `entries` in its catalog. After `~` letters are in
 * the font H, after `^` codes of two bytes in one that does not tell what they read as, after `&` codes in one whose
 * predefined CMap the library does not have (9.7.5.2), after `%` codes of ASCII in two bytes. The DW2 of these three is
 * malformed: one number, not two (9.7.4.3). After `!` codes are in a Type 3 font without Widths (9.6.4), which has 41.
 * With nothing after its first character a line only selects its font.
 */
function pdfOf(pages: readonly (readonly Line[] | Sheet)[], entries = ""): string {
  const first = 13;
  const digits = Array.from({ length: DIGITS }, (_, digit) => [CODE_0 + digit, `003${digit}`] as const);
  const maps = [...READS.map((text, at) => [CODE_A + at, text] as const), ...digits];
  const objects = [
    `<< /Type /Catalog /Pages 2 0 R ${entries}>>`,
    `<< /Type /Pages /Kids [${pages.map((_, index) => `${first + 2 * index} 0 R`).join(" ")}] /Count ${pages.length} >>`,
    "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>",
    "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /ToUnicode 5 0 R >>",
    stream(`/CIDInit /ProcSet findresource begin 12 dict begin begincmap /CMapName /H def /CMapType 2 def
1 begincodespacerange <00> <FF> endcodespacerange
${maps.length} beginbfchar ${maps.map(([code, text]) => `<${hexOf(code)}> <${text}>`).join(" ")} endbfchar
endcmap CMapName currentdict /CMap defineresource pop end end`),
    "<< /Type /Font /Subtype /Type0 /BaseFont /SLTest /Encoding /Identity-H /DescendantFonts [8 0 R] >>",
    "<< /Type /Font /Subtype /Type0 /BaseFont /SLTest /Encoding /90ms-RKSJ-H /DescendantFonts [8 0 R] >>",
    "<< /Type /Font /Subtype /CIDFontType2 /BaseFont /SLTest /CIDSystemInfo << /Registry (Test) /Ordering (Test) /Supplement 0 >> /DW 500 /DW2 [880] /FontDescriptor << /Type /FontDescriptor /FontName /SLTest /Flags 4 /FontBBox [0 0 1000 1000] /ItalicAngle 0 /Ascent 800 /Descent 0 /CapHeight 800 /StemV 80 >> >>",
    "<< /Type /Font /Subtype /Type0 /BaseFont /SLTest /Encoding /Identity-H /DescendantFonts [8 0 R] /ToUnicode 10 0 R >>",
    stream(`/CIDInit /ProcSet findresource begin 12 dict begin begincmap /CMapName /D def /CMapType 2 def
1 begincodespacerange <0000> <FFFF> endcodespacerange
1 beginbfrange <0020> <007E> <0020> endbfrange
endcmap CMapName currentdict /CMap defineresource pop end end`),
    "<< /Type /Font /Subtype /Type3 /FontBBox [0 0 1000 1000] /FontMatrix [0.001 0 0 0.001 0 0] /FirstChar 65 /LastChar 65 /Encoding << /Differences [65 /A] >> /CharProcs << /A 12 0 R >> /Resources << >> >>",
    stream("1000 0 0 0 1000 1000 d1 0 0 1000 1000 re f"),
    ...pages.flatMap((page, index) => {
      const { entries: more = "/MediaBox [0 0 300 400]", lines } = "lines" in page ? page : { lines: page };
      return [
        `<< /Type /Page /Parent 2 0 R ${more} /Resources << /Font << /F 3 0 R /H 4 0 R /U 6 0 R /J 7 0 R /D 9 0 R /T 11 0 R >> >> /Contents ${
          first + 1 + 2 * index
        } 0 R >>`,
        stream(lines.map(lineOf).join("\n")),
      ];
    }),
  ];
  let bytes = "%PDF-1.7\n";
  const offsets = objects.map((object, index) => {
    const at = bytes.length;
    bytes += `${index + 1} 0 obj\n${object}\nendobj\n`;
    return `${String(at).padStart(10, "0")} 00000 n \n`;
  });
  const start = bytes.length;
  bytes += `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n${offsets.join("")}`;
  bytes += `trailer\n<< /Root 1 0 R /Size ${objects.length + 1} >>\nstartxref\n${start}\n%%EOF\n`;
  return bytes;
}

/** Adds PDFs with these names: pages for `pdfOf`, or what it gave. */
async function add(
  page: ToolPage,
  files: Readonly<Record<string, readonly (readonly Line[] | Sheet)[] | string>>,
): Promise<void> {
  const made = Object.entries(files).map(([name, pages]) => [name, typeof pages === "string" ? pages : pdfOf(pages)]);
  await page.run(`const files = new DataTransfer();
for (const [name, text] of ${JSON.stringify(made)}) {
  files.items.add(new File([text], name));
}
const input = await until("a file input", () => document.querySelector("input[type=file]"));
input.files = files.files;
input.dispatchEvent(new Event("change", { bubbles: true }));`);
}

/** `WORDS` of the file `name` on the desk, not opened strictly, as that refuses a font without Widths. */
async function wordsIn(page: ToolPage, name: string): Promise<unknown> {
  const bytes = (await page.download(`Download ${name}`)).join(",");
  return await page.run(`const { Document, Source } = globalThis.starlightpdf;
const pdf = await Document.open(await Source.fromBytes(new Uint8Array([${bytes}])));
${WORDS}`);
}

/** Opens Find and looks for `text`; gives what it says, which is waited for, and `told`. */
async function find(page: ToolPage, text: string, told: string): Promise<[found: unknown, told: string]> {
  if ((await page.run(`return ${FOUND};`)) === null) {
    await page.click("Find");
  }
  await page.fill(FIND, text);
  return [await page.settled(FOUND, told), told];
}

export { add, FIND, FOUND, find, type Line, pdfOf, WORDS, wordsIn };
