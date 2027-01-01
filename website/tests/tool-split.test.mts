import assert from "node:assert/strict";
import { it } from "node:test";
import { corpus, LIMIT, onTool, type PdfPage } from "./tool.mts";

const PAGES = corpus("split", "pages.pdf");
const FORM = corpus("split", "form-fields.pdf");
const TARGET = corpus("insert", "target.pdf");
/** Opens with the password `user`. */
const ENCRYPTED = corpus("encryption", "r4-aes-128.pdf");

// What tests/corpus-generators/split.py gives the pages; `pages` reads no array of contents.
const FIRST: PdfPage = { content: "BT /F1 24 Tf 72 700 Td (a) Tj ET", rotation: 90, size: [612, 792] };
const SECOND: PdfPage = { content: "q 100 0 0 100 50 50 cm /Im1 Do Q", rotation: 180, size: [590, 770] };
const THIRD: PdfPage = { content: "BT /F1 12 Tf 30 30 Td (aa) Tj ET", rotation: 270, size: [280, 380] };
const FOURTH: PdfPage = { content: "", rotation: 0, size: [420, 595] };
const FIFTH: PdfPage = { content: "BT /F1 12 Tf 60 60 Td (aaaa) Tj ET", rotation: 90, size: [450, 650] };

/** The desk with pages.pdf and form-fields.pdf on it. */
const BOTH = [
  ["pages.pdf", "Page 1", "Page 2", "Page 3", "Page 4", "Page 5"],
  ["form-fields.pdf", "Page 1", "Page 2"],
];
/** Whether the panel says that what the focused input holds is wrong, and refuses to split. */
const REFUSED = `[
  document.activeElement.getAttribute("aria-invalid") === "true",
  Boolean(document.querySelector("[data-slot=field-error]")?.checkVisibility()),
  [...document.querySelectorAll("button")].find((key) => nameOf(key) === "Split now").matches("[aria-disabled=true]"),
]`;
const LOSES = 'document.querySelectorAll(".tray-mark[data-mark=loss]").length';
const CATALOG = "return await pdf.object({ id: await pdf.catalog() });";

it("every 2 pages of 5 make three files, marked beforehand", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(PAGES);
    await page.click("Split");
    await page.fill("Pages per file", "1.5");
    assert.deepEqual(await page.settled(REFUSED, [true, true, true]), [true, true, true]);
    await page.fill("Pages per file", "2");
    assert.deepEqual(
      ...(await page.desk(["pages.pdf", "Page 1, File 1", "Page 2", "Page 3, File 2", "Page 4", "Page 5, File 3"])),
    );
    await page.click("Split now");
    assert.deepEqual(
      ...(await page.desk(
        ["pages-1.pdf", "Page 1", "Page 2"],
        ["pages-2.pdf", "Page 1, page 3 of pages.pdf", "Page 2, page 4 of pages.pdf"],
        ["pages-3.pdf", "Page 1, page 5 of pages.pdf"],
      )),
    );
    assert.deepEqual(await page.pages("pages-1.pdf"), [FIRST, SECOND]);
    assert.deepEqual(await page.pages("pages-2.pdf"), [THIRD, FOURTH]);
    assert.deepEqual(await page.pages("pages-3.pdf"), [FIFTH]);
  });
});

it("a wrong number stays as it was typed, and nothing is cut", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(PAGES);
    await page.click("Split");
    const field = `[...document.querySelectorAll("input")].find((input) => nameOf(input) === "Pages per file")`;
    const marked =
      "document.querySelectorAll(\".tray[aria-label='pages.pdf'] [role=option][aria-label*=File]\").length";
    for (const wrong of ["0", "2.5"]) {
      await page.fill("Pages per file", wrong);
      // Leaving the field changes nothing.
      await page.press("tab");
      const found = `[${field}?.value, ${field}?.getAttribute("aria-invalid"), ${marked}]`;
      assert.deepEqual(await page.settled(found, [wrong, "true", 0]), [wrong, "true", 0]);
    }
  });
});

it("files are split into so many, as even as can be", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(PAGES, FORM);
    assert.deepEqual(...(await page.desk(...BOTH)));
    await page.click("Split");
    await page.check("Into N");
    await page.fill("Number of files", "3");
    // Two pages do not make three files.
    const told = 'document.querySelector("[role=dialog]").textContent.includes("form-fields.pdf")';
    assert.equal(await page.settled(told, true), true);
    await page.click("Split now");
    const [, form = []] = BOTH;
    assert.deepEqual(
      ...(await page.desk(
        ["pages-1.pdf", "Page 1", "Page 2"],
        ["pages-2.pdf", "Page 1, page 3 of pages.pdf", "Page 2, page 4 of pages.pdf"],
        ["pages-3.pdf", "Page 1, page 5 of pages.pdf"],
        form,
      )),
    );
  });
});

it("files are split before each selected page", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(PAGES);
    await page.click("Split");
    const modes = '[...document.querySelectorAll("[role=dialog] [role=radio]")].map(nameOf)';
    const [some, all] = [
      ["Every N", "Into N", "Ranges"],
      ["Every N", "Into N", "Ranges", "Selected"],
    ];
    assert.deepEqual(await page.settled(modes, some), some);
    await page.pick("pages.pdf", 2);
    await page.pick("pages.pdf", 5, "ctrlKey");
    assert.deepEqual(await page.settled(modes, all), all);
    await page.check("Selected");
    assert.deepEqual(
      ...(await page.desk(["pages.pdf", "Page 1, File 1", "Page 2, File 2", "Page 3", "Page 4", "Page 5, File 3"])),
    );
    await page.click("Split now");
    assert.deepEqual(
      ...(await page.desk(
        ["pages-1.pdf", "Page 1"],
        ["pages-2.pdf", ...[1, 2, 3].map((number) => `Page ${number}, page ${number + 1} of pages.pdf`)],
        ["pages-3.pdf", "Page 1, page 5 of pages.pdf"],
      )),
    );
  });
});

it("the names of ten parts sort as the parts do", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.give(
      "ten.pdf",
      `const pdf = await Document.create();
for (let index = 0; index < 10; index += 1) {
  await pdf.insertBlankPage({ height: 9, width: 9 });
}`,
    );
    await page.click("Split");
    await page.click("Split now");
    const names = '[...document.querySelectorAll(".tray")].map(nameOf).filter((_, index) => index % 9 === 0)';
    assert.deepEqual(await page.settled(names, ["ten-01.pdf", "ten-10.pdf"]), ["ten-01.pdf", "ten-10.pdf"]);
  });
});

it("ranges make a file each, once they are right", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(PAGES);
    await page.click("Split");
    await page.check("Ranges");
    await page.fill("Page ranges", "");
    assert.deepEqual(await page.settled(REFUSED, [false, false, true]), [false, false, true]);
    for (const wrong of ["1-3, 6", "0", "2-", "1;2", "1,,2"]) {
      await page.fill("Page ranges", wrong);
      assert.deepEqual(await page.settled(REFUSED, [true, true, true]), [true, true, true], wrong);
      await page.fill("Page ranges", "1");
      assert.deepEqual(await page.settled(REFUSED, [false, false, false]), [false, false, false]);
    }
    await page.fill("Page ranges", " 2 - 3,5-4, 2");
    assert.deepEqual(
      ...(await page.desk([
        "pages.pdf",
        "Page 1, left out",
        "Page 2, Files 1, 3",
        "Page 3",
        "Page 4",
        "Page 5, File 2",
      ])),
    );
    await page.press("enter");
    assert.deepEqual(await page.pages("pages-1.pdf"), [SECOND, THIRD]);
    assert.deepEqual(await page.pages("pages-2.pdf"), [FIFTH, FOURTH]);
    assert.deepEqual(await page.pages("pages-3.pdf"), [SECOND]);
  });
});

it("pages in no part look left out, in words too, while the ranges say so", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(PAGES);
    await page.click("Split");
    await page.check("Ranges");
    // Of each page: the words over it, and whether it is dimmed.
    const looks = `[...document.querySelectorAll("[role=option]")].map((found) => [
  [...found.querySelectorAll("span")].some((text) => text.textContent.trim() === "Left out" && text.checkVisibility()),
  Number(getComputedStyle(found.querySelector(".page-frame")).opacity) < 1,
])`;
    const [kept, out] = [
      [false, false],
      [true, true],
    ];
    await page.fill("Page ranges", "1-2, 5");
    assert.deepEqual(
      ...(await page.desk([
        "pages.pdf",
        "Page 1, File 1",
        "Page 2",
        "Page 3, left out",
        "Page 4, left out",
        "Page 5, File 2",
      ])),
    );
    assert.deepEqual(await page.settled(looks, [kept, kept, out, out, kept]), [kept, kept, out, out, kept]);
    await page.fill("Page ranges", "1-2, 4-5");
    assert.deepEqual(await page.settled(looks, [kept, kept, out, kept, kept]), [kept, kept, out, kept, kept]);
    await page.press("escape");
    assert.deepEqual(...(await page.desk(["pages.pdf", "Page 1", "Page 2", "Page 3", "Page 4", "Page 5"])));
    const all = Array.from({ length: 5 }, () => kept);
    assert.deepEqual(await page.settled(looks, all), all);
  });
});

it("the selected files are split in one step, and those the ranges do not fit stay", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(PAGES, FORM, TARGET);
    const target = ["target.pdf", "Page 1", "Page 2"];
    assert.deepEqual(...(await page.desk(...BOTH, target)));
    await page.click("Select pages.pdf", "checkbox");
    await page.click("Select form-fields.pdf", "checkbox");
    await page.click("Split");
    await page.click("Split now");
    assert.deepEqual(
      ...(await page.desk(
        ["pages-1.pdf", "Page 1"],
        ["pages-2.pdf", "Page 1, page 2 of pages.pdf"],
        ["pages-3.pdf", "Page 1, page 3 of pages.pdf"],
        ["pages-4.pdf", "Page 1, page 4 of pages.pdf"],
        ["pages-5.pdf", "Page 1, page 5 of pages.pdf"],
        ["form-fields-1.pdf", "Page 1"],
        ["form-fields-2.pdf", "Page 1, page 2 of form-fields.pdf"],
        target,
      )),
    );
    await page.click("Undo");
    assert.deepEqual(...(await page.desk(...BOTH, target)));

    await page.click("Split");
    await page.check("Ranges");
    await page.fill("Page ranges", "3-5");
    const left = 'document.querySelector("[role=dialog] .makes")?.textContent.includes("form-fields.pdf") ?? false';
    assert.equal(await page.settled(left, true), true);
    await page.click("Split now");
    const [, form = []] = BOTH;
    assert.deepEqual(
      ...(await page.desk(
        ["pages-1.pdf", ...[1, 2, 3].map((number) => `Page ${number}, page ${number + 2} of pages.pdf`)],
        form,
        target,
      )),
    );
  });
});

it("the marks go with the panel", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(FORM);
    await page.click("Split");
    assert.deepEqual(...(await page.desk(["form-fields.pdf", "Page 1, File 1", "Page 2, File 2"])));
    await page.press("escape");
    assert.deepEqual(...(await page.desk(["form-fields.pdf", "Page 1", "Page 2"])));
  });
});

it("a bookmark added to a page is in each part that has the page", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(PAGES);
    await page.click("Details");
    await page.fill("New bookmark", "Chapter");
    await page.fill("Page", "2");
    await page.press("enter");
    await page.click("Close");
    await page.click("Split");
    await page.check("Ranges");
    await page.fill("Page ranges", "1-3, 2-4");
    await page.click("Split now");
    // The page is the second of one part and the first of the other (ISO 32000-2:2020, 12.3.2.2: a page's object).
    for (const [part, index] of [
      ["pages-1.pdf", 1],
      ["pages-2.pdf", 0],
    ] as const) {
      const led = `const [bookmark] = await Array.fromAsync(pdf.bookmarks());
const { target, title } = await bookmark.info();
return [title, target];`;
      assert.deepEqual(await page.read(part, led), ["Chapter", `#page=${index + 1}`], part);
    }
  });
});

it("the panel does without its file, and goes on once it is back", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(FORM);
    await page.click("Split");
    const marked = ["form-fields.pdf", "Page 1, File 1", "Page 2, File 2"];
    assert.deepEqual(...(await page.desk(marked)));
    await page.click("More for form-fields.pdf");
    await page.click("Remove", "menuitem");
    assert.deepEqual(...(await page.desk()));
    const refused = '[...document.querySelectorAll("button")].find((key) => nameOf(key) === "Split now")?.ariaDisabled';
    assert.equal(await page.settled(refused, "true"), "true");
    await page.shortcut("z");
    assert.deepEqual(...(await page.desk(marked)));
    await page.click("Split now");
    assert.deepEqual(
      ...(await page.desk(["form-fields-1.pdf", "Page 1"], ["form-fields-2.pdf", "Page 1, page 2 of form-fields.pdf"])),
    );
    // Undone while the panel shows the parts: they go, and their marks.
    await page.click("Add blank page to form-fields-1.pdf");
    await page.click("Split");
    await page.click("Undo");
    await page.click("Undo");
    assert.deepEqual(...(await page.desk(marked)));
    await page.press("escape");
    assert.deepEqual(...(await page.desk(["form-fields.pdf", "Page 1", "Page 2"])));
  });
});

it("each part keeps the information dictionary", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("info", "full.pdf"));
    // It has one page, which stays in one piece.
    await page.click("Add blank page to full.pdf");
    await page.click("Split");
    await page.click("Split now");
    for (const part of ["full-1.pdf", "full-2.pdf"]) {
      // What tests/conformance/info.tsv lists of full.pdf.
      assert.deepEqual(await page.read(part, "return await pdf.infoDictionary();"), {
        author: "日本語",
        created: "1998-12-23T19:52:00-08:00",
        creator: "Hand (written)",
        keywords: "PDF, 😀",
        modified: "2024-02-29T12:34:56Z",
        producer: "StarlightPDF tests",
        subject: "Ελληνικά",
        title: "Café — € 5",
      });
    }
  });
});

it("parts lose the bookmarks of other pages and the password, as their trays say, and keep form fields", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await page.choose(FORM, corpus("bookmarks", "read.pdf"));
    assert.deepEqual(
      ...(await page.desk(
        ["form-fields.pdf", "Page 1", "Page 2"],
        ["read.pdf", "Page 1", "Page 2", "Page 3", "Page 4"],
      )),
    );
    await page.click("Split");
    await page.click("Split now");
    // Those of read.pdf.
    assert.equal(await page.settled(LOSES, 4), 4);
    // Its field is on page 1 (tests/conformance/fields.tsv).
    const fields = `const infos = await Promise.all((await Array.fromAsync(pdf.fields())).map((found) => found.info()));
return infos.map(({ name, value }) => [name, value]);`;
    assert.deepEqual(await page.read("form-fields-1.pdf", fields), [["Name", "Ada"]]);
    // ISO 32000-2:2020, 7.7.2.
    assert.equal(String(await page.read("form-fields-2.pdf", CATALOG)).includes("/AcroForm"), false);
    // Page 2 is the target of the first bookmark, page 1 that of the one in it; the last leads to a URI
    // (tests/conformance/bookmarks.tsv).
    const titles = `const infos = await Promise.all((await Array.fromAsync(pdf.bookmarks())).map((found) => found.info()));
return infos.map(({ title }) => title);`;
    assert.deepEqual(await page.read("read-1.pdf", titles), ["Inner", "Web"]);
    assert.deepEqual(await page.read("read-2.pdf", titles), ["Part — Løn", "Web"]);

    await page.choose(ENCRYPTED);
    await page.fill("Password", "user");
    await page.press("enter");
    // Its one page three times.
    await page.click("Select r4-aes-128.pdf", "checkbox");
    await page.click("Duplicate");
    await page.click("Select r4-aes-128.pdf", "checkbox");
    await page.click("Duplicate");
    await page.click("Split");
    await page.fill("Pages per file", "2");
    await page.click("Split now");
    assert.equal(await page.read("r4-aes-128-1.pdf", "return (await pdf.encryption()).cipher;"), "Unencrypted");
  });
});
