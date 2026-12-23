import assert from "node:assert/strict";
import { it } from "node:test";
import { corpus, LIMIT, onTool } from "./tool.mts";

const LOCKED = corpus("encryption", "r6-aes-256.pdf");
const ALSO_LOCKED = corpus("encryption", "r4-aes-128.pdf");
const NO_PASSWORD = corpus("encryption", "r3-empty-user-password.pdf");
const PLAIN = corpus("insert", "target.pdf");
// What tests/corpus-generators/security.py gives the page.
const PAGE = { content: "BT /F1 24 Tf 72 700 Td (Secret page) Tj ET", rotation: 0, size: [612, 792] };
const CIPHER = "return (await pdf.encryption()).cipher;";

it("a locked file opens with its password only, and its copy without one", { timeout: LIMIT }, async () => {
  await onTool("#unlock", async (page) => {
    await page.choose(LOCKED);
    // The dialog on opening a file.
    await page.click("Cancel");
    assert.deepEqual(await page.tray("input", ["r6-aes-256.pdf"]), ["r6-aes-256.pdf"]);
    await page.reach("Password");
    await page.type("wrong");
    await page.press("enter");
    assert.equal(await page.settled('document.activeElement.getAttribute("aria-invalid")', "true"), "true");
    assert.deepEqual(await page.tray("output", []), []);
    await page.run("document.activeElement.select();");
    await page.type("user");
    await page.press("enter");
    assert.deepEqual(await page.pages("r6-aes-256-unlocked.pdf"), [PAGE]);
    assert.equal(await page.read("r6-aes-256-unlocked.pdf", CIPHER), "Unencrypted");
  });
});

it("only an encrypted file can be unlocked, even one with no password", { timeout: LIMIT }, async () => {
  await onTool("#unlock", async (page) => {
    await page.choose(PLAIN);
    const disabled = `[...document.querySelectorAll("button")]
  .find((key) => nameOf(key) === "Remove password")?.getAttribute("aria-disabled")`;
    assert.equal(await page.settled(disabled, "true"), "true");
    await page.choose(NO_PASSWORD);
    await page.click("Remove target.pdf");
    await page.click("Remove password");
    assert.equal(await page.read("r3-empty-user-password-unlocked.pdf", CIPHER), "Unencrypted");
  });
});

it("a password typed for one file is not offered to the next", { timeout: LIMIT }, async () => {
  await onTool("#unlock", async (page) => {
    for (const path of [LOCKED, ALSO_LOCKED]) {
      await page.choose(path);
      await page.click("Cancel");
    }
    const names = ["r6-aes-256.pdf", "r4-aes-128.pdf"];
    assert.deepEqual(await page.tray("input", names), names);
    await page.fill("Password", "user");
    await page.click("Remove r6-aes-256.pdf");
    assert.deepEqual(await page.tray("input", names.slice(1)), names.slice(1));
    const typed = `[...document.querySelectorAll("main input")].find((input) => nameOf(input) === "Password")?.value`;
    assert.equal(await page.settled(typed, ""), "");
  });
});
