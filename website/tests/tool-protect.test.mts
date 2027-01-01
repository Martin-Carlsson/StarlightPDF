// The panel that protects files with passwords.
import assert from "node:assert/strict";
import { it } from "node:test";
import { corpus, inTray, LIMIT, onTool, type ToolPage } from "./tool.mts";

const TARGET = corpus("insert", "target.pdf");
const LINKS = corpus("insert", "links.pdf");
/** Opens with the password `user`. */
const ENCRYPTED = corpus("encryption", "r4-aes-128.pdf");
const WRONG = "InvalidPassword";
const PANEL = 'document.querySelector("[role=dialog]")';
const REFUSED = `[...document.querySelectorAll("[role=dialog] button")].find((key) => nameOf(key) === "Protect now")?.ariaDisabled === "true"`;
const CHANGE = "Password to change permissions";

/** What protects the PDF in `bytes` once `password` opens it, or why it does not. */
async function protectionOf(page: ToolPage, bytes: Uint8Array, password: string | null): Promise<unknown> {
  return await page.run(`const { Document, Source } = globalThis.starlightpdf;
try {
  const pdf = await Document.open(await Source.fromBytes(new Uint8Array([${bytes.join(",")}])), null, {
    password: ${JSON.stringify(password)} ?? undefined,
    strict: true,
  });
  const { cipher, restrictions } = await pdf.encryption();
  return { cipher, pages: await pdf.pageCount(), restrictions: [...restrictions].sort() };
} catch (error) {
  return error.code;
}`);
}

/** Applies the panel, which closes. */
async function protect(page: ToolPage): Promise<void> {
  await page.click("Protect now");
  await page.run(`await until("the panel to close", () => !${PANEL});`);
}

/** Page expression: the text that shows under the field `name`, in the panel. */
function errorOf(name: string): string {
  return `[...document.querySelectorAll("[role=dialog] input")].find((input) => nameOf(input) === ${JSON.stringify(name)})
  ?.closest("[data-slot=field]")?.querySelector("[data-slot=field-error]")?.textContent ?? ""`;
}

/** Waits until PDFs are on the device, all written whole, and `plain` of them open without a password; gives the text of all files. */
async function stored(page: ToolPage, plain: number): Promise<string> {
  return (await page.run(`const read = async (directory, found = []) => {
  for await (const handle of directory.values()) {
    if (handle.kind === "directory") {
      await read(handle, found);
    } else {
      found.push([handle.name, new TextDecoder("latin1").decode(await (await handle.getFile()).arrayBuffer())]);
    }
  }
  return found;
};
let found;
for (let left = 100; left > 0; left -= 1) {
  // One may be going just now.
  const files = await read(await navigator.storage.getDirectory()).catch(() => []);
  const pdfs = files.filter(([, text]) => text.startsWith("%PDF-"));
  found = [pdfs.length, pdfs.filter(([, text]) => !text.includes("/Encrypt ")).length];
  if (found[0] > 0 && found[1] === ${plain} && !files.some(([name]) => name.endsWith(".crswap"))) {
    return files.flat().join();
  }
  await new Promise((done) => setTimeout(done, 50));
}
throw new Error("PDFs on the device, and plain ones: " + found);`)) as string;
}

it("a password to open is asked of all who open the file, until undone", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET);
    await page.click("Protect");
    assert.equal(await page.settled(REFUSED, true), true);
    // Not in what older protection takes, and as others may type it: composed or not (ISO 32000-2:2020, 7.6.4.3.3).
    await page.fill("Password to open", "жé");
    await protect(page);
    const bytes = await page.download("Download target.pdf");
    const expected = { cipher: "Aes256", pages: 2, restrictions: [] };
    assert.deepEqual(await protectionOf(page, bytes, "жe\u0301"), expected);
    assert.equal(await protectionOf(page, bytes, null), WRONG);
    assert.equal(await protectionOf(page, bytes, "же"), WRONG);
    await page.click("Undo");
    const plain = await page.download("Download target.pdf");
    assert.equal(((await protectionOf(page, plain, null)) as typeof expected).cipher, "Unencrypted");
  });
});

it("what others may not do is written, and needs a password of its own", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET);
    await page.click("Protect");
    await page.click("Print", "checkbox");
    await page.click("Fill in forms", "checkbox");
    await page.fill("Password to open", "same");
    assert.equal(await page.settled(REFUSED, true), true);
    // As the password to open gives all rights if it is that too (7.6.4.1).
    await page.fill(CHANGE, "same");
    assert.equal(await page.settled(REFUSED, true), true);
    await page.fill(CHANGE, "other");
    await page.fill("Password to open", "");
    await page.check("Older readers");
    await protect(page);
    const bytes = await page.download("Download target.pdf");
    // Bits 3 and 12 are of printing, 6 and 9 of forms: comments go with the first of these (Table 22).
    const restrictions = ["Annotate", "FillForms", "Print", "PrintHighQuality"];
    assert.deepEqual(await protectionOf(page, bytes, null), { cipher: "Aes128", pages: 2, restrictions });
    assert.deepEqual(await protectionOf(page, bytes, "other"), { cipher: "Aes128", pages: 2, restrictions });
  });
});

it("a password that would not open the file everywhere is refused, by its characters", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET);
    await page.click("Protect");
    await page.check("Older readers");
    // PDFDocEncoding has no Cyrillic (D.3).
    await page.fill("Password to open", "aжb");
    await page.run(`await until("why", () => (${errorOf("Password to open")}).includes("ж"));`);
    assert.equal(await page.settled(REFUSED, true), true);
    // The 33rd byte would not count (7.6.4.3.2, step a).
    await page.fill("Password to open", "a".repeat(33));
    await page.run(`await until("why", () => (${errorOf("Password to open")}).includes("32"));`);
    await page.fill("Password to open", "a".repeat(32));
    assert.equal(await page.settled(REFUSED, false), false);
    await page.check("AES-256");
    // Each is two bytes in UTF-8, of which 127 count (7.6.4.3.3).
    await page.fill("Password to open", "ж".repeat(64));
    assert.equal(await page.settled(REFUSED, true), true);
    await page.fill("Password to open", "ж".repeat(63));
    assert.equal(await page.settled(REFUSED, false), false);
  });
});

it("the files selected get new protection in place of what they had", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(ENCRYPTED);
    await page.fill("Password", "user");
    await page.click("Open");
    await page.run(`await until("its tray", () => ${inTray("r4-aes-128.pdf", "[role=option]")});`);
    await page.choose(TARGET, LINKS);
    await page.run(`await until("the trays", () => document.querySelectorAll(".tray").length === 3);`);
    await page.pick("r4-aes-128.pdf", 1);
    await page.pick("target.pdf", 1, "ctrlKey");
    await page.click("Protect");
    await page.fill("Password to open", "new");
    await protect(page);
    for (const name of ["r4-aes-128.pdf", "target.pdf"]) {
      const bytes = await page.download(`Download ${name}`);
      assert.equal(await protectionOf(page, bytes, "user"), WRONG);
      assert.equal(((await protectionOf(page, bytes, "new")) as { cipher: string }).cipher, "Aes256");
    }
    const links = await page.download("Download links.pdf");
    assert.equal(((await protectionOf(page, links, null)) as { cipher: string }).cipher, "Unencrypted");
  });
});

it("on the device a protected file is only as protected, and comes back locked", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    const secret = "qX7-never-kept";
    await page.choose(TARGET);
    await stored(page, 1);
    await page.click("Protect");
    await page.fill("Password to open", secret);
    await protect(page);
    await stored(page, 0);
    await page.click("Undo");
    await stored(page, 1);
    await page.click("Redo");
    const kept = await stored(page, 0);
    await page.reload();
    await page.run(`await until("it to be locked", () => ${inTray("target.pdf", "[data-mark=password]")});`);
    const all = await page.run("return JSON.stringify([{ ...localStorage }, { ...sessionStorage }]);");
    assert.ok(!`${kept}${all}`.includes(secret));
  });
});

it("undone, a file is on the device as it was, and comes back without a password", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET);
    await page.click("Protect");
    await page.fill("Password to open", "gone");
    await protect(page);
    await stored(page, 0);
    await page.click("Undo");
    await stored(page, 1);
    await page.remembered();
    await page.reload();
    assert.deepEqual(...(await page.desk(["target.pdf", "Page 1", "Page 2"])));
    const bytes = await page.download("Download target.pdf");
    assert.equal(((await protectionOf(page, bytes, null)) as { cipher: string }).cipher, "Unencrypted");
  });
});

it("passwords that the encryption takes for one are refused as one", { timeout: LIMIT }, async () => {
  const why = `document.getElementById([...document.querySelectorAll("[role=dialog] button")]
  .find((key) => nameOf(key) === "Protect now")?.getAttribute("aria-describedby"))?.textContent.trim() ?? null`;
  await onTool(async (page) => {
    await page.choose(TARGET);
    await page.click("Protect");
    await page.click("Print", "checkbox");
    await page.fill("Password to open", "x2");
    await page.fill(CHANGE, "x3");
    assert.equal(await page.settled(REFUSED, false), false);
    await page.fill(CHANGE, "x2");
    assert.equal(await page.settled(REFUSED, true), true);
    const one = await page.run(`return ${why};`);
    // AES-256 takes them in NFKC (7.6.4.3.3; RFC 4013, 2.2), older encryption as one byte each (7.6.4.3.2).
    await page.fill(CHANGE, "x²");
    assert.equal(await page.settled(why, one), one);
    await page.check("Older readers");
    assert.equal(await page.settled(REFUSED, false), false);
  });
});

it("a password to open and one to change permissions each open the file", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET);
    await page.click("Protect");
    await page.click("Print", "checkbox");
    await page.fill("Password to open", "reader");
    await page.fill(CHANGE, "owner");
    await protect(page);
    const bytes = await page.download("Download target.pdf");
    const expected = { cipher: "Aes256", pages: 2, restrictions: ["Print", "PrintHighQuality"] };
    assert.deepEqual(await protectionOf(page, bytes, "reader"), expected);
    assert.deepEqual(await protectionOf(page, bytes, "owner"), expected);
    assert.equal(await protectionOf(page, bytes, null), WRONG);
  });
});

/** Page script: a document of `count` pages. */
function pages(count: number): string {
  return `const pdf = await Document.create();
for (let left = ${count}; left > 0; left -= 1) {
  await pdf.insertBlankPage({ height: 90, width: 90 });
}`;
}

/** Page script: before a document of three pages is saved, `first` runs; the panel tries passwords on others. */
function beforeSaving(first: string): string {
  return `const { prototype } = globalThis.starlightpdf.Document;
const { save } = prototype;
prototype.save = async function (...given) {
  if ((await this.pageCount()) === 3) {
    ${first}
  }
  return await save.apply(this, given);
};`;
}

async function ciphers(page: ToolPage, password: string | null): Promise<unknown[]> {
  const found: unknown[] = [];
  for (const name of ["a.pdf", "b.pdf"]) {
    const protection = await protectionOf(page, await page.download(`Download ${name}`), password);
    found.push(typeof protection === "string" ? protection : (protection as { cipher: string }).cipher);
  }
  return found;
}

it("a file that cannot be protected leaves the others protected, and is named", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.give("a.pdf", pages(3));
    await page.give("b.pdf", pages(2));
    // Opening them saves too.
    await page.run(`await until("the trays", () => document.querySelectorAll(".tray").length === 2);`);
    await page.click("Protect");
    await page.fill("Password to open", "secret");
    await page.run(beforeSaving('throw new Error("full");'));
    await page.click("Protect now");
    const toast = 'document.querySelector("[data-slot=toast]")?.textContent.includes("a.pdf") ?? false';
    assert.equal(await page.settled(toast, true), true);
    assert.deepEqual(await ciphers(page, "secret"), ["Unencrypted", "Aes256"]);
  });
});

it("protecting that is cancelled protects nothing", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.give("b.pdf", pages(2));
    await page.give("a.pdf", pages(3));
    // Opening them saves too.
    await page.run(`await until("the trays", () => document.querySelectorAll(".tray").length === 2);`);
    await page.click("Protect");
    await page.fill("Password to open", "secret");
    await page.run(`const held = Promise.withResolvers();
globalThis.release = held.resolve;
${beforeSaving("globalThis.waits = true;\n    await held.promise;")}`);
    await page.click("Protect now");
    await page.run(`await until("the second file", () => globalThis.waits);
document.querySelector(".panel-cancel").click();
release();`);
    assert.equal(await page.settled('document.querySelector(".panel-cancel")', null), null);
    assert.deepEqual(await ciphers(page, null), ["Unencrypted", "Unencrypted"]);
  });
});
