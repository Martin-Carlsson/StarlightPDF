// The site as an app: installed, without a connection, given files by the system, and in a newer version.
import assert from "node:assert/strict";
import { it } from "node:test";
import { COPIED, newer, OK, type Read, readBuilt, serve } from "./browser.mts";
import { evaluate, withPage } from "./library.mts";
import { type Asked, corpus, LIMIT, launching, onTool, onToolAt, type PdfPage, type ToolPage } from "./tool.mts";

const TARGET = corpus("insert", "target.pdf");
const TWO = ["target.pdf", "Page 1", "Page 2"];
// What tests/corpus-generators/insert.py gives the pages.
const FIRST: PdfPage = { content: "/X Do", rotation: 270, size: [100, 50] };
const SECOND: PdfPage = { ...FIRST, content: "3 w /X Do" };
/** Page script: waits until the files are on the device. */
const REMEMBERED =
  'await until("all to be remembered", () => dispatchEvent(new Event("beforeunload", { cancelable: true })));';
/** Waits until the page has loaded; a tab starts with an empty one, which has. */
const LOADED = `new Promise((done) => {
  location.protocol === "http:" && document.readyState === "complete" ? done() : addEventListener("load", done);
})`;
/** What no page asks for, but the copy of the site has. */
const ONLY_COPIED = "/docs/llms-full.txt";
/** Page script: has the service worker copy the site, as the tool's page does; gives whether there is a copy. */
const COPY = `const { port1, port2 } = new MessageChannel();
const answer = new Promise((done) => {
  port1.onmessage = ({ data }) => done(data.kept);
});
(await navigator.serviceWorker.ready).active.postMessage("keep a copy", [port2]);
return await answer;`;
/** Page expression: whether the open panel says that the tool works without a connection. */
const CLAIM = `document.querySelector("[role=dialog]")?.textContent.includes("It works without a connection too")`;
/** As Chrome gives a page the files it is opened with, by name; the last again when the page is loaded again. */
const LAUNCH = await launching(TARGET);
/** The paths of the scripts of the pages. */
const NODES = /immutable.nodes.*\.js$/u;
/** The path of the script that starts a page, and what the browser says once it is damaged. */
const [ENTRY, DAMAGED] = [/immutable.entry.start.*\.js$/u, /SyntaxError/u];
/** What the browser says of a page that is not there. */
const MISSING = /404/u;
const STYLES = /\.css$/u;
const IMMUTABLE = /immutable/u;
const HEADING = 'document.querySelector("h1")?.textContent.trim()';

it("without a connection, a page loaded before opens, isolated, and works; so does the documentation", {
  timeout: LIMIT,
}, async () => {
  const site = await serve("");
  const problems = await onToolAt(`${site.origin}/`, async (page) => {
    await page.run(COPIED);
    // The largest file, which the tool had loaded.
    assert.equal(site.served.filter(({ path }) => path.endsWith(".wasm")).length, 1);
    await site.close();
    await page.reload();
    assert.equal(await page.run("return crossOriginIsolated;"), true);
    await page.choose(TARGET);
    assert.deepEqual(...(await page.desk(TWO)));
    await page.click("Split");
    await page.fill("Pages per file", "1");
    await page.click("Split now");
    assert.deepEqual(await page.pages("target-1.pdf"), [FIRST]);
    assert.deepEqual(await page.pages("target-2.pdf"), [SECOND]);
    await page.click("Your files stay on your device");
    assert.equal(await page.settled(CLAIM, true), true);
    await page.visit("/docs/installation");
    assert.equal(await page.settled(HEADING, "Installation"), "Installation");
    // Within the page, as SvelteKit goes.
    await page.run(`document.querySelector("a[href='/docs/quick-start']").click();`);
    assert.equal(await page.settled(HEADING, "Quick start"), "Quick start");
  }).finally(async () => site.close());
  assert.deepEqual(problems, []);
});

it("who only reads the documentation gets no copy of the site", { timeout: LIMIT }, async () => {
  const site = await serve("");
  try {
    const copies = await withPage(`${site.origin}/docs`, async (send) => {
      await evaluate(send, LOADED);
      // As long as the tool's page takes to ask for one, and more.
      return evaluate(
        send,
        `navigator.serviceWorker.ready
  .then(() => new Promise((done) => requestIdleCallback(() => setTimeout(done, 3000))))
  .then(async () => caches.keys())`,
      );
    });
    assert.deepEqual(copies, []);
    assert.ok(!site.served.some(({ path }) => path === ONLY_COPIED));
  } finally {
    await site.close();
  }
});

it("only a whole copy of the site counts: what is lacking comes with the next visit", { timeout: LIMIT }, async () => {
  let fails = true;
  const copying = Promise.withResolvers<void>();
  const held = Promise.withResolvers<void>();
  const site = await serve("", async (name) => {
    if (`/${name}` === ONLY_COPIED && fails) {
      copying.resolve();
      await held.promise;
      throw new Error("the site has a fault");
    }
    return await readBuilt(name);
  });
  try {
    await onToolAt(
      `${site.origin}/`,
      async (page) => {
        /** Fails if there is a copy, or the page says so. */
        async function lacks(): Promise<void> {
          assert.equal(await page.run(COPY), false);
          assert.equal(await page.run('return (await caches.match("/")) === undefined;'), true);
          assert.equal(await page.run(`return ${CLAIM};`), false);
        }
        await page.click("Your files stay on your device");
        await copying.promise;
        assert.equal(await page.run(`return ${CLAIM};`), false);
        held.resolve();
        await lacks();
        fails = false;
        await page.run("for (const name of await caches.keys()) { await caches.delete(name); }");
        // As where the browser stops amid its writes: all is there but the library's module.
        await page.runInWorker(
          `globalThis.addAll = Cache.prototype.addAll;
Cache.prototype.addAll = async function (requests) {
  for (const request of requests) {
    const { url } = new Request(request);
    await (url.endsWith(".wasm") || this.put(url, await fetch(url)));
  }
};`,
          "service_worker",
        );
        await page.reload();
        await page.click("Your files stay on your device");
        await lacks();
        await page.runInWorker("Cache.prototype.addAll = globalThis.addAll;", "service_worker");
        await page.reload();
        await page.run(COPIED);
        await page.click("Your files stay on your device");
        assert.equal(await page.settled(CLAIM, true), true);
        await site.close();
        await page.reload();
        await page.choose(TARGET);
        assert.deepEqual(...(await page.desk(TWO)));
      },
      [],
    );
  } finally {
    await site.close();
  }
});

it("a version that comes while the one before is copied does not mix with it", { timeout: LIMIT }, async () => {
  const next = await newer();
  let isOut = false;
  let isOver = false;
  const site = await serve("", async (name) => {
    isOut ||= `/${name}` === ONLY_COPIED;
    // For a while the host has the scripts of both.
    return await (isOver || (isOut && !name.startsWith("_app/")) ? next(name) : readBuilt(name));
  });
  try {
    const problems = await onToolAt(`${site.origin}/`, async (page) => {
      assert.equal(await page.run(COPY), false);
      isOver = true;
      await page.reload();
      assert.equal(await page.settled('"newer" in (document.documentElement?.dataset ?? {})', true), true);
      await page.choose(TARGET);
      assert.deepEqual(...(await page.desk(TWO)));
    });
    assert.deepEqual(problems, []);
  } finally {
    await site.close();
  }
});

for (const [what, match] of Object.entries({
  "does not answer": 'Promise.reject(new Error("damaged"))',
  "gives files that cannot be read":
    "Promise.resolve(new Response(new ReadableStream({ start: (body) => body.error(new Error()) })))",
})) {
  it(`the site opens while the browser's storage ${what}`, { timeout: LIMIT }, async () => {
    const asked: Asked[] = [];
    await onTool(
      async (page) => {
        await page.run(COPIED);
        // Of the copy of the scripts, only that it fails: read or not, it is given as it comes.
        await page.runInWorker(
          `const { match } = CacheStorage.prototype;
CacheStorage.prototype.match = function (path, options) {
  return ${what === "does not answer"} || path === "/" || path === "/heal.js" ? ${match} : match.call(this, path, options);
};`,
          "service_worker",
        );
        await page.reload();
        await page.choose(TARGET);
        assert.deepEqual(...(await page.desk(TWO)));
      },
      { asked },
    );
  });
}

/** Page script: runs `what` for each copied file that `pattern` matches, and marks the copied page; gives whether some did. */
function damage(pattern: RegExp, what: string): string {
  return `let count = 0;
for (const name of await caches.keys()) {
  const cache = await caches.open(name);
  const page = await cache.match("/");
  const text = (await page.text()).replace("<html", "<html data-copy");
  await cache.put("/", new Response(text, { headers: page.headers }));
  for (const { url } of await cache.keys()) {
    if (${pattern}.test(url)) {
      ${what};
      count += 1;
    }
  }
}
return count > 0;`;
}

/** Page script: waits for a page that is not of the damaged copy; the document is empty at first. */
const FROM_SITE = 'await until("the page from the site", () => document.querySelector("html:not([data-copy])"));';
const BROKEN = "await cache.put(url, new Response('(', { headers: { 'content-type': 'text/javascript' } }))";
for (const [what, pattern, change, isOld] of [
  ["a script is gone, as is its version", /immutable.*\.js$/u, "await cache.delete(url)", true],
  ["the first script is damaged", ENTRY, BROKEN, false],
  ["the first script is damaged, and what is to notice", /immutable.entry.start.*\.js$|heal\.js$/u, BROKEN, false],
  ["the scripts of the page are damaged", NODES, BROKEN, false],
  ["the library is damaged", /\.wasm$/u, "await cache.put(url, new Response('('))", false],
] as const) {
  it(`the page opens from the site again if ${what} in its copy`, { timeout: LIMIT }, async () => {
    const next = await newer();
    let read: Read = readBuilt;
    let isAway = false;
    async function given(name: string): Promise<Uint8Array | string> {
      if (isAway && name === "index.html") {
        isAway = false;
        throw new Error("the site has a fault");
      }
      return await read(name);
    }
    const site = await serve("", given, false);
    function loads(): number {
      return site.served.filter(({ path, status }) => path === "/" && status === OK).length;
    }
    try {
      await onToolAt(`${site.origin}/`, async (page) => {
        await page.run(COPIED);
        assert.equal(await page.run(damage(pattern, change)), true);
        read = isOld ? next : read;
        const before = loads();
        // So the copy opens.
        isAway = true;
        await page.reload("", false);
        await page.run(FROM_SITE);
        await page.choose(TARGET);
        assert.deepEqual(...(await page.desk(TWO)));
        // And is copied again.
        await page.run(COPIED);
        // Whether the site answers, the page, and its copy: so it was loaded again once.
        assert.equal(loads() - before, 3);
        await site.close();
        await page.reload();
      });
    } finally {
      await site.close();
    }
  });
}

const NO_SCRIPTS = '!document.querySelector("link[rel=modulepreload]")';
for (const [what, pattern, change, ended, script] of [
  ["", NODES, BROKEN, NO_SCRIPTS, ""],
  [
    ", and another tab has dropped the copy",
    NODES,
    BROKEN,
    NO_SCRIPTS,
    "for (const name of await caches.keys()) await caches.delete(name);",
  ],
  [", for want of the library", /\.wasm$/u, "await cache.put(url, new Response('('))", "globalThis.failed", ""],
] as const) {
  it(`the page opens from the site again if it gave up before what is to notice came${what}`, {
    timeout: LIMIT,
  }, async () => {
    const come = Promise.withResolvers<void>();
    let isLate = false;
    const site = await serve(
      "",
      async (name) => {
        await (isLate && name.endsWith("heal.js") ? come.promise : null);
        return await readBuilt(name);
      },
      false,
    );
    try {
      await onToolAt(`${site.origin}/`, async (page) => {
        await page.run(COPIED);
        await page.run(damage(pattern, change));
        isLate = true;
        await page.reload('addEventListener("starlightpdf:failed", () => { globalThis.failed = true; });', false);
        await page.run(`await until("the end of the page", () => ${ended});\nglobalThis.old = true;\n${script}`);
        come.resolve();
        await page.run('await until("another page", () => !globalThis.old);');
        await page.choose(TARGET);
        assert.deepEqual(...(await page.desk(TWO)));
      });
    } finally {
      come.resolve();
      await site.close();
    }
  });
}

it("the page of a copy opens from the site again though another tab has dropped the copy, and its version is gone", {
  timeout: LIMIT,
}, async () => {
  const next = await newer();
  const come = Promise.withResolvers<void>();
  let read: Read = readBuilt;
  let isAway = false;
  const site = await serve(
    "",
    async (name) => {
      if (isAway && name === "index.html") {
        isAway = false;
        throw new Error("the site has a fault");
      }
      await (read === next && name === "heal.js" ? come.promise : null);
      return await read(name);
    },
    false,
  );
  try {
    await onToolAt(`${site.origin}/`, async (page) => {
      await page.run(COPIED);
      // So nothing of the page but itself is of the copy.
      assert.equal(await page.run(damage(IMMUTABLE, "await cache.delete(url)")), true);
      read = next;
      isAway = true;
      await page.run("globalThis.old = true;\nlocation.reload();");
      await page.run(`await until("the page of the copy", () => !globalThis.old && document.querySelector("[data-copy]"));
for (const name of await caches.keys()) await caches.delete(name);`);
      come.resolve();
      await page.run(FROM_SITE);
      await page.choose(TARGET);
      assert.deepEqual(...(await page.desk(TWO)));
    });
  } finally {
    come.resolve();
    await site.close();
  }
});

it("only copies of earlier versions are deleted", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.run(COPIED);
    const [own] = (await page.run("return await caches.keys();")) as string[];
    await page.run(`await caches.open("site-1");\nawait caches.open("${own}1");`);
    const origin = String(await page.run("return location.origin;"));
    await page.run('location.href = "about:blank";');
    await page.visit(`${origin}/`);
    await page.run(`await until("the page", () => location.pathname === "/" && document.querySelector(".tool"));`);
    assert.deepEqual(await page.run("return (await caches.keys()).toSorted();"), [own, `${own}1`]);
  });
});

/** Page expression: whether the page is of the version that `newer` gives. */
const NEWER = '"newer" in (document.documentElement?.dataset ?? {})';
/** Page expression: the key that is there once a version newer than the page is. */
const RELOAD = `document.querySelector(".display-reload")?.textContent.trim() ?? null`;

it("the newest version opens, though the browser has a copy of the one before", { timeout: LIMIT }, async () => {
  const next = await newer();
  let read: Read = readBuilt;
  const site = await serve("", async (name) => read(name));
  try {
    const problems = await onToolAt(`${site.origin}/`, async (page) => {
      await page.run(COPIED);
      await page.choose(TARGET);
      assert.deepEqual(...(await page.desk(TWO)));
      await page.run(REMEMBERED);
      // The files of the version before are gone.
      read = next;
      await page.visit("/docs/installation");
      assert.equal(await page.run(`return ${NEWER};`), true);
      await page.run(`document.querySelector("a[href='/docs/quick-start']").click();`);
      assert.equal(await page.settled(HEADING, "Quick start"), "Quick start");
      await page.visit("/");
      assert.equal(await page.run(`return ${NEWER};`), true);
      assert.deepEqual(...(await page.desk(TWO)));
    });
    assert.deepEqual(problems, []);
  } finally {
    await site.close();
  }
});

it("the copy opens if the site takes too long", { timeout: LIMIT }, async () => {
  const late = Promise.withResolvers<void>();
  let isLate = false;
  const site = await serve("", async (name) => {
    await (isLate && name === "index.html" ? late.promise : null);
    return await readBuilt(name);
  });
  try {
    const problems = await onToolAt(`${site.origin}/`, async (page) => {
      await page.run(COPIED);
      isLate = true;
      await page.reload();
      await page.choose(TARGET);
      assert.deepEqual(...(await page.desk(TWO)));
    });
    assert.deepEqual(problems, []);
  } finally {
    late.resolve();
    await site.close();
  }
});

it("without a connection, the newest copy opens, and what it needs", { timeout: LIMIT }, async () => {
  const next = await newer();
  let read: Read = readBuilt;
  const site = await serve("", async (name) => read(name));
  try {
    const problems = await onToolAt(`${site.origin}/`, async (page) => {
      await page.run(COPIED);
      read = next;
      await page.run("await (await navigator.serviceWorker.ready).update();");
      // Once the newer one is copied.
      assert.equal(await page.settled(RELOAD, "Reload"), "Reload");
      await site.close();
      for (const path of ["/docs/installation", "/"]) {
        await page.visit(path);
        assert.equal(await page.run(`return ${NEWER};`), true, path);
      }
      await page.choose(TARGET);
      assert.deepEqual(...(await page.desk(TWO)));
    });
    assert.deepEqual(problems, []);
  } finally {
    await site.close();
  }
});

it("a version newer than the page waits until Reload is pressed, which loses nothing", { timeout: LIMIT }, async () => {
  const next = await newer();
  let read: Read = readBuilt;
  const site = await serve("", async (name) => read(name));
  const copies = "return (await caches.keys()).length;";
  /** Fails unless the page is of the version before and says that there is a newer one. */
  async function outdated(page: ToolPage): Promise<void> {
    assert.equal(await page.settled(RELOAD, "Reload"), "Reload");
    assert.deepEqual(...(await page.display("target.pdf", "New version ready")));
    assert.equal(await page.run(`return ${NEWER};`), false);
  }
  /** Fails unless the page shows the file without the page deleted. */
  async function edited(page: ToolPage): Promise<void> {
    assert.deepEqual(...(await page.desk(["target.pdf", "Page 1, page 2 of target.pdf"])));
  }
  try {
    const problems = await onToolAt(`${site.origin}/`, async (page) => {
      await page.run(COPIED);
      await page.choose(TARGET);
      assert.deepEqual(...(await page.desk(TWO)));
      await page.run(REMEMBERED);
      read = async (name) => {
        if (name === "index.html") {
          throw new Error("the site has a fault");
        }
        return await next(name);
      };
      await page.run("await (await navigator.serviceWorker.ready).update();");
      await outdated(page);
      // From the copy.
      await page.reload();
      await outdated(page);
      read = next;
      await page.pick("target.pdf", 1);
      await page.click("Delete");
      await page.run("globalThis.old = true;");
      await page.click("Reload for the new version");
      await page.run('await until("the new version", () => !globalThis.old);');
      assert.equal(await page.settled(NEWER, true), true);
      await edited(page);
      assert.equal(await page.settled(RELOAD, null), null);
      // The older copy goes once there is one of this and no page is open that may need it.
      await page.run(COPY);
      assert.equal(await page.run(copies), 2);
      await page.run('location.href = "about:blank";');
      await page.visit(`${site.origin}/`);
      await edited(page);
      assert.equal(await page.run(copies), 1);
    });
    assert.deepEqual(problems, []);
  } finally {
    await site.close();
  }
});

it("files that the system opens with the app are added, once", { timeout: LIMIT }, async () => {
  // What comes before the page takes it waits.
  const first = `${LAUNCH}\nglobalThis.waiting = ["first.pdf"];`;
  await onTool(async (page) => {
    await page.visit("/docs");
    await page.visit("/", first);
    const one = ["first.pdf", "Page 1", "Page 2"];
    assert.deepEqual(...(await page.desk(one)));
    await page.run('globalThis.launch("second.pdf");');
    const both = [one, ["second.pdf", "Page 1", "Page 2"]];
    assert.deepEqual(...(await page.desk(...both)));
    await page.run(REMEMBERED);
    await page.reload(first);
    await page.run('globalThis.launch("third.pdf");');
    assert.deepEqual(...(await page.desk(...both, ["third.pdf", "Page 1", "Page 2"])));
  });
});

for (const [what, pattern, change] of [
  ["a script", ENTRY, BROKEN],
  ["the library", /\.wasm$/u, "await cache.put(url, new Response('('))"],
] as const) {
  it(`a file that the system opens is there though ${what} of the copy is damaged`, { timeout: LIMIT }, async () => {
    const site = await serve("", readBuilt, false);
    try {
      await onToolAt(`${site.origin}/`, async (page) => {
        await page.run(COPIED);
        await page.run(damage(pattern, change));
        await page.run('location.href = "about:blank";');
        await page.visit(`${site.origin}/`, `${LAUNCH}\nglobalThis.waiting = ["first.pdf"];`);
        assert.deepEqual(...(await page.desk(["first.pdf", "Page 1", "Page 2"])));
      });
    } finally {
      await site.close();
    }
  });
}

it("the page is not loaded again for styles that are still to come", { timeout: LIMIT }, async () => {
  const [notices, styles] = [Promise.withResolvers<void>(), Promise.withResolvers<void>()];
  const first = new TextDecoder().decode(await readBuilt("index.html"));
  let isLate = false;
  const site = await serve(
    "",
    async (name) => {
      if (isLate && name.endsWith("heal.js")) {
        await notices.promise;
      } else if (isLate && STYLES.test(name) && !first.includes(name)) {
        await styles.promise;
      }
      return await readBuilt(name);
    },
    false,
  );
  try {
    await onToolAt(`${site.origin}/`, async (page) => {
      await page.run(COPIED);
      await page.run(damage(STYLES, "await cache.delete(url)"));
      isLate = true;
      await page.reload();
      await page.choose(TARGET);
      assert.deepEqual(...(await page.desk(TWO)));
      const loading = '[...document.querySelectorAll("link[rel=stylesheet]")].some(({ sheet }) => !sheet)';
      assert.equal(await page.settled(loading, true), true);
      await page.run(`globalThis.asked = [];
const { postMessage } = ServiceWorker.prototype;
ServiceWorker.prototype.postMessage = function (what, ...rest) {
  asked.push(what);
  postMessage.call(this, what, ...rest);
};`);
      notices.resolve();
      // Once it has run.
      await page.run('await import("/heal.js");');
      styles.resolve();
      assert.equal(await page.settled(loading, false), false);
      assert.equal(await page.run('return globalThis.asked?.includes("drop the copy");'), false);
    });
  } finally {
    notices.resolve();
    styles.resolve();
    await site.close();
  }
});

it("a panel that fails before what is to notice came does not load the page again", { timeout: LIMIT }, async () => {
  const come = Promise.withResolvers<void>();
  let isLate = false;
  const site = await serve(
    "",
    async (name) => {
      await (isLate && name === "heal.js" ? come.promise : null);
      return await readBuilt(name);
    },
    false,
  );
  try {
    await onToolAt(`${site.origin}/`, async (page) => {
      await page.run(COPIED);
      isLate = true;
      // As in a browser that is never idle, where the panels are not there before.
      await page.reload("globalThis.requestIdleCallback = () => 0;");
      await page.choose(TARGET);
      assert.deepEqual(...(await page.desk(TWO)));
      await page.block("*/_app/immutable/*");
      await page.click("Split");
      await page.run('await named("button", "Try again");');
      await page.run('addEventListener("starlightpdf:reloads", () => { globalThis.reloads = true; });');
      come.resolve();
      // Once it has run, and its question is answered.
      await page.run('await import("/heal.js");');
      await page.run(`while ((await caches.keys()).length > 0) await new Promise((done) => setTimeout(done, 50));
await new Promise((done) => setTimeout(done, 500));`);
      assert.equal(await page.run("return globalThis.reloads;"), undefined);
      await page.run('await named("button", "Try again");');
    });
  } finally {
    come.resolve();
    await site.close();
  }
});

it("the documentation works though the copy of the site is damaged", { timeout: LIMIT }, async () => {
  await onTool(
    async (page) => {
      await page.run(COPIED);
      await page.run(damage(ENTRY, BROKEN));
      await page.visit("/docs/installation");
      await page.run(`document.querySelector("a[href='/docs/quick-start']").click();`);
      assert.equal(await page.settled(HEADING, "Quick start"), "Quick start");
    },
    { expected: DAMAGED },
  );
});

it("if files that the system opened cannot be passed on, the tool says so", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.visit(
      "/docs",
      `${LAUNCH}
Object.defineProperty(navigator.serviceWorker, "ready", { get: () => new Promise(() => undefined) });`,
    );
    await page.run('globalThis.launch("first.pdf", "second.pdf");');
    const told = `document.querySelector("[data-slot=toast]")?.innerText.includes("2 files not opened") ?? false`;
    assert.equal(await page.settled(`location.pathname === "/" && (${told})`, true), true);
    assert.equal(await page.settled("location.hash", ""), "");
  });
});

for (const path of ["/docs", "/no-such-page"]) {
  it(`files that the system opens with the app at ${path} open in the tool`, { timeout: LIMIT }, async () => {
    await onTool(
      async (page) => {
        await page.visit(path, LAUNCH);
        await page.run(`document.querySelector("body").dataset.old = "";
globalThis.launch("first.pdf", "gone.pdf", "second.pdf");`);
        const both = [
          ["first.pdf", "Page 1", "Page 2"],
          ["second.pdf", "Page 1", "Page 2"],
        ];
        assert.deepEqual(...(await page.desk(...both)));
        const told = `document.querySelector("[data-slot=toast]")?.textContent.includes("gone.pdf")`;
        assert.equal(await page.settled(told, true), true);
        assert.equal(await page.run("return crossOriginIsolated;"), true);
        // Not again.
        await page.run(REMEMBERED);
        await page.reload();
        assert.deepEqual(...(await page.desk(...both)));
      },
      { expected: MISSING },
    );
  });
}

it("a browser can install the site, by a key in the top row where it offers that", { timeout: LIMIT }, async () => {
  const site = await serve("");
  try {
    await withPage(`${site.origin}/`, async (send) => {
      await evaluate(send, LOADED);
      const { errors } = (await send("Page.getAppManifest", {})) as { errors?: unknown };
      assert.deepEqual(errors, []);
      const { installabilityErrors } = (await send("Page.getInstallabilityErrors", {})) as {
        installabilityErrors?: unknown;
      };
      assert.deepEqual(installabilityErrors, []);
      const found = await evaluate(
        send,
        `(async () => {
  const { icons, start_url: start } = await (await fetch(document.querySelector("link[rel=manifest]").href)).json();
  const touch = document.querySelector("link[rel=apple-touch-icon]");
  const sizes = [];
  for (const { sizes: said, src } of [...icons, { sizes: "180x180", src: touch.href }]) {
    const { height, width } = await createImageBitmap(await (await fetch(src)).blob());
    sizes.push([said, width + "x" + height]);
  }
  return { sizes, start };
})()`,
      );
      const sizes = ["192x192", "512x512", "512x512", "180x180"].map((size) => [size, size]);
      assert.deepEqual(found, { sizes, start: "/" });
    });
  } finally {
    await site.close();
  }
  await onTool(async (page) => {
    // The browser's own offer comes when it likes, and a test cannot answer what that asks.
    await page.visit(
      "/",
      `addEventListener("beforeinstallprompt", (event) => event.isTrusted && event.stopImmediatePropagation(), true);`,
    );
    await page.run(
      'await until("the tool", () => !document.querySelector(".display")?.textContent.includes("Loading"));',
    );
    assert.equal(await page.run('return document.querySelector(".install-key");'), null);
    await page.run(`const offer = new Event("beforeinstallprompt", { cancelable: true });
offer.prompt = async () => {
  globalThis.asked = true;
};
dispatchEvent(offer);`);
    await page.click("Install as an app");
    assert.equal(await page.settled("globalThis.asked", true), true);
    assert.equal(await page.settled('document.querySelector(".install-key")', null), null);
  });
});
