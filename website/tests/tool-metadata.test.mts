import assert from "node:assert/strict";
import { it } from "node:test";
import { corpus, LIMIT, onTool } from "./tool.mts";

const LOCKED = corpus("encryption", "r6-aes-256.pdf");
const INFO = corpus("info", "full.pdf");
const BOOKMARKS = corpus("bookmarks", "read.pdf");
// What tests/conformance/info.tsv lists of full.pdf.
const BEFORE = {
  author: "日本語",
  creator: "Hand (written)",
  keywords: "PDF, 😀",
  producer: "StarlightPDF tests",
  subject: "Ελληνικά",
  title: "Café — € 5",
};
/** What screen readers were last told. */
const ANNOUNCED = "document.querySelector(\"[data-ui-sdk-announcer='']\")?.textContent ?? null";
const FIELDS = `Object.fromEntries(["Author", "Creator", "Keywords", "Producer", "Subject", "Title"].map((label) =>
  [label.toLowerCase(), [...document.querySelectorAll("main input")].find((input) => nameOf(input) === label)?.value]))`;
const ROWS = `[...document.querySelectorAll("main [role=treeitem] .hint")]
  .map((target) => target.previousElementSibling.textContent)`;
// The top level of read.pdf, whose first bookmark alone is open.
const SHOWN = ["Part — Løn", "Ωmega 𝄞", "Café ✓", "Named GoTo", "GoTo", "Web"];

it("the info dictionary is shown, and only what is typed changes", { timeout: LIMIT }, async () => {
  await onTool("#metadata", async (page) => {
    await page.choose(INFO);
    assert.deepEqual(await page.settled(FIELDS, BEFORE), BEFORE);
    // Reaching a field by Tab selects its text.
    await page.reach("Title");
    await page.type("Naïve 名");
    await page.reach("Subject");
    await page.press("delete");
    await page.click("Save");
    const info = await page.read(
      "full-edited.pdf",
      `const { author, creator, keywords, producer, subject, title } = await pdf.infoDictionary();
return { author, creator, keywords, producer, subject, title };`,
    );
    assert.deepEqual(info, { ...BEFORE, subject: "", title: "Naïve 名" });
  });
});

it("bookmarks are shown, and one is added after them", { timeout: LIMIT }, async () => {
  await onTool("#metadata", async (page) => {
    await page.choose(BOOKMARKS);
    assert.deepEqual(await page.settled(ROWS, SHOWN), SHOWN);
    await page.reach("New bookmark");
    await page.type("Chapter");
    await page.reach("Page");
    // Past the last of the 4 pages.
    await page.type("9");
    await page.press("enter");
    assert.deepEqual(await page.settled(ROWS, [...SHOWN, "Chapter"]), [...SHOWN, "Chapter"]);
    assert.equal(await page.settled(ANNOUNCED, "Chapter added, page 4"), "Chapter added, page 4");
    await page.click("Save");
    const top = await page.read(
      "read-edited.pdf",
      `const found = [];
for await (const bookmark of pdf.bookmarks()) {
  const { target, title } = await bookmark.info();
  found.push([title, target]);
}
return found;`,
    );
    // The targets of read.pdf as 12.3.2 of ISO 32000-2:2020 and RFC 8118 have them.
    assert.deepEqual(top, [
      ["Part — Løn", "#page=2&view=Fit"],
      ["GoTo", "#page=4&zoom=200,20,20"],
      ["Web", "https://example.com/a"],
      ["Chapter", "#page=4"],
    ]);
  });
});

it("untouched fields keep their line breaks", { timeout: LIMIT }, async () => {
  await onTool("#metadata", async (page) => {
    const kept = { subject: "s\r\nt", title: "one\ntwo" };
    await page.give(
      "lines.pdf",
      `const pdf = await Document.create();
await pdf.insertBlankPage();
await pdf.setInfoDictionary(${JSON.stringify(kept)});`,
    );
    await page.fill("Author", "Ada");
    await page.click("Save");
    const info = await page.read(
      "lines-edited.pdf",
      `const { author, subject, title } = await pdf.infoDictionary();
return { author, subject, title };`,
    );
    assert.deepEqual(info, { author: "Ada", ...kept });
  });
});

it("unlocking a file keeps the focus in the panel", { timeout: LIMIT }, async () => {
  await onTool("#metadata", async (page) => {
    await page.choose(LOCKED);
    await page.click("Cancel");
    await page.click("Unlock");
    await page.fill("Password", "user");
    await page.press("enter");
    const focused = `document.querySelector(".fields") !== null &&
  document.activeElement.closest("[role=tabpanel]") !== null`;
    assert.equal(await page.settled(focused, true), true);
  });
});
