// Keeps the desk on the device, so that it is there again when the page is opened next. One tab does so at a time.
import { createLocalStorage, createPreference, createSessionStorage } from "@ui-sdk/core";
import { toast } from "@ui-sdk/svelte/toast";
import { plainly } from "../library.ts";
import { previews } from "../previews.ts";
import { checker } from "../tools/repair/checker.svelte.ts";
import { keptReports } from "../tools/repair/reports.svelte.ts";
import { desk } from "./desk.svelte.ts";
import { type DeskFile, newId, sourcesOf } from "./file.ts";
import { learnForm, toldForms } from "./forms.svelte.ts";
import { counted } from "./names.ts";
import { sealed } from "./seal.ts";
import type { PdfSource, Source } from "./source.ts";
import { openStore, type Store } from "./store.ts";
import { isNewer, pack, packAllTyped, sealerOf, unpack } from "./stored.ts";

/** In milliseconds: until another tab that does not answer is told of. */
const LATE = 4000;
/** In milliseconds: how long a tab whose turn has come leaves it to the one before, which may only be loaded again, and how often it looks. */
const [YIELD, LOOK] = [3000, 100];
const [TURN, BACK] = ["starlightpdf:desk", "starlightpdf:back"];
const LIST = new Intl.ListFormat("en");

const preference = createPreference({
  attribute: "data-keep",
  defaultValue: "on",
  storage: createLocalStorage("starlightpdf:keep"),
  values: ["off", "on"],
});

/** `elsewhere`: another tab has the desk that is kept. `none`: this browser cannot, or what it has cannot be read. */
export type Keeping = "elsewhere" | "none" | "off" | "on" | "starting";

/** What a tab asks the others, and what the one that has the turn says. */
const [ASK, HERE] = ["who has the turn?", "here"];

/** The browser's id of the page that had the turn last in this tab: it is there still once the tab is loaded again. */
const had = createSessionStorage("starlightpdf:had");

/** Whether this tab had the turn before it was loaded again. A tab opened from it has a copy of `had`. */
function isBack(): boolean {
  const [navigation] = performance.getEntriesByType("navigation");
  return had.get() !== null && navigation instanceof PerformanceNavigationTiming && navigation.type !== "navigate";
}

/** Waits until this tab has the lock `name`; gives what lets it go, else it is held until the tab is closed. */
async function hold(name: string): Promise<() => void> {
  const { promise, resolve } = Promise.withResolvers<() => void>();
  navigator.locks
    .request(name, async () => {
      const over = Promise.withResolvers<void>();
      resolve(over.resolve);
      await over.promise;
    })
    // The page is closing.
    .catch(() => undefined);
  return await promise;
}

/** Whether, for a while from now, a tab loaded again wants its turn back. */
async function isWantedBack(): Promise<boolean> {
  for (let waited = 0; waited < YIELD; waited += LOOK) {
    const { held = [] } = await navigator.locks.query();
    if (held.some(({ name }) => name === BACK)) {
      return true;
    }
    await new Promise((done) => {
      setTimeout(done, LOOK);
    });
  }
  return false;
}

/** The browser's id of the page that has the turn, if any. */
async function holder(): Promise<string | undefined> {
  const { held = [] } = await navigator.locks.query();
  return held.find(({ name }) => name === TURN)?.clientId;
}

/**
 * Waits until this tab is the one that keeps the desk, which it is until it is closed. `last` is what `had` was, and
 * `isOther` says whether another tab has answered.
 */
async function takeTurn(last: string | null, isOther: () => boolean): Promise<void> {
  if (isBack()) {
    const letGo = hold(BACK);
    await hold(TURN);
    (await letGo)();
  } else {
    const before = await holder();
    const letGo = await hold(TURN);
    // The browser may take a while to end the page that this tab left, which does not come back.
    const left = before === last && !isOther();
    if (before !== undefined && !left && (await isWantedBack())) {
      letGo();
      // Behind the one that wants it back.
      await hold(BACK).then((free) => free());
      await takeTurn(last, isOther);
      return;
    }
  }
  had.set((await holder()) ?? "");
}

/** Takes the turn: `true` once this tab has it, `false` if another has, and `turn` for when that is over. */
function askForTurn(last: string | null): { soon: Promise<boolean>; turn: Promise<true> } {
  const talk = new BroadcastChannel(TURN);
  const other = Promise.withResolvers<false>();
  let [answered, has] = [false, false];
  talk.addEventListener("message", ({ data }) => {
    if (data === HERE) {
      answered = true;
      other.resolve(false);
    } else if (has) {
      talk.postMessage(HERE);
    }
  });
  talk.postMessage(ASK);
  const turn = takeTurn(last, () => answered).then((): true => {
    has = true;
    talk.postMessage(HERE);
    return true;
  });
  setTimeout(other.resolve, LATE, false);
  return { soon: Promise.race([turn, other.promise]), turn };
}

function isFull(error: unknown): boolean {
  return error instanceof DOMException && error.name === "QuotaExceededError";
}

/** Why something was not kept, as text. */
function reasonOf(error: unknown): string {
  return isFull(error) ? "the browser has no room left" : plainly(error);
}

const STILL_THERE = "Your files are still in this browser";

/** How many files are named at most. */
const NAMED = 3;

/** What is told by one message that says how things are now. */
const ABOUT = "keep";

/** Whether the browser may take `size` more bytes. */
async function hasRoom(size: number): Promise<boolean> {
  const { quota = Number.POSITIVE_INFINITY, usage = 0 } = await navigator.storage.estimate();
  return quota - usage > size;
}

/** What is written, each new once it changes. */
interface Written {
  readonly files: typeof desk.files;
  readonly forms: ReturnType<typeof toldForms>;
  readonly reports: ReturnType<typeof keptReports>;
  readonly rows: typeof desk.rows;
}

function writtenNow(): Written {
  return { files: desk.files, forms: toldForms(), reports: keptReports(), rows: desk.rows };
}

/** As if nothing was: what is there now is written next. */
function nothingWritten(): Written {
  return { files: [], forms: new Map(), reports: new Map(), rows: new Map() };
}

async function inMemory(blob: Blob): Promise<Blob> {
  return new Blob([await blob.arrayBuffer()], { type: blob.type });
}

/** Has the bytes of `source` no longer read from the device. */
async function takeOff(source: Source): Promise<void> {
  if (source.kind === "blank") {
    return;
  }
  source.blob = await inMemory(source.blob);
  if (source.kind === "pdf" && source.seal) {
    const { seal } = source;
    source.seal = { ...seal, blob: await inMemory(seal.blob) };
  }
}

function takesPassword(source: Source): boolean {
  return source.kind === "pdf" && source.asks;
}

/** Waits until nothing reads a file. */
async function still(): Promise<void> {
  do {
    await desk.rest();
    await checker.idle();
    await previews.idle();
  } while (desk.job !== null || desk.opening.length > 0 || checker.job !== null);
}

class Keeper {
  state: Keeping = $state("starting");
  /** Whether the user wants the files kept. */
  wanted = $state(true);
  /** Whether it is being switched or cleared. */
  busy = $state(false);
  /** Why sources could not be written, and what was typed into files, by their ids. */
  unkept: ReadonlyMap<string, string> = $state.raw(new Map());
  /** Whether anything is on the device. */
  holds = $state(false);
  /** Whether that is of a newer version of the page, so to be left as it is, unless files are not to be remembered. */
  isNewer = $state(false);
  /** The ids of those that were, and of seals. */
  readonly #kept = new Set<string>();
  /** Why the last changes could not be written, as text; null if they were. */
  #failing: string | null = $state(null);
  /** The files that the user was told are not kept. */
  #missed = "";
  #store: Store | null = null;
  /** What was written last. */
  #written: Written = writtenNow();
  /** Whether a write is to come that has not begun. */
  #waiting = false;
  /** Whether something here is not written yet. */
  #pending = $state(false);
  /** One turn of the switch at a time. */
  #turning = Promise.resolve();
  /** One thing at a time. */
  #work = Promise.resolve();

  /** The files here that could not be written, and why, as text; null for none. */
  readonly missing: string | null = $derived.by(() => {
    const files = desk.files.filter((file) => this.misses(file));
    const [why] = files.flatMap((file) => [file, ...sourcesOf(file)]).flatMap(({ id }) => this.unkept.get(id) ?? []);
    return why === undefined
      ? null
      : `${files.length > NAMED ? counted(files.length, "file") : LIST.format(files.map(({ name }) => name))} ${files.length === 1 ? "is" : "are"} not remembered: ${why}.`;
  });

  /** Why files are not remembered though they are to be, or cannot be, as text; null if nothing is in the way. */
  readonly refusal: string | null = $derived.by(() => {
    if (this.state === "none" && this.isNewer) {
      return "What was remembered is from a newer version of this page, so files are not remembered. Reload for that version.";
    }
    if (this.state === "none") {
      return this.holds
        ? "What was remembered cannot be read, so files are not remembered. Remove all files to start again."
        : "This browser cannot remember files: download them before you close this page.";
    }
    if (this.state === "elsewhere") {
      return this.wanted ? "Open in another tab: files here are remembered once it is closed." : null;
    }
    return this.missing ?? (this.#failing && `Your last changes are not remembered: ${this.#failing}.`);
  });

  /** Whether files are being written, or are about to be. */
  readonly saving: boolean = $derived(
    this.wanted && desk.files.length > 0 && (this.state === "off" || (this.state === "on" && this.#pending)),
  );

  /** Whether all files here are remembered. */
  readonly keeps: boolean = $derived(
    this.wanted && this.state === "on" && desk.files.length > 0 && !this.#pending && this.refusal === null,
  );

  /** What becomes of the files here, as text. */
  readonly status: string = $derived.by(() => {
    if (this.refusal !== null) {
      return this.refusal;
    }
    if (!this.wanted) {
      return "Files are gone once you close this page.";
    }
    if (this.state === "starting") {
      return "Looking for files from last time.";
    }
    if (this.saving) {
      return "Saving…";
    }
    return desk.files.length > 0 ? "Your files are remembered." : "Files you add are remembered.";
  });

  /** Whether closing the page loses files, or the last changes to them. */
  readonly loses: boolean = $derived(
    desk.files.length > 0 && (this.state !== "on" || this.missing !== null || this.#failing !== null || this.#pending),
  );

  /** Whether part of `file` could not be written. */
  misses(file: DeskFile): boolean {
    return this.state === "on" && [file, ...sourcesOf(file)].some(({ id }) => this.unkept.has(id));
  }

  /** Brings back what was kept, before anything else opens; follows the choice made in any tab. */
  start(): void {
    const last = had.get();
    if (!isBack()) {
      // Of the tab that opened this one, or from before this one left the page.
      had.remove();
    }
    this.wanted = preference.get().value === "on";
    preference.subscribe(({ value }) => {
      this.wanted = value === "on";
      this.#turning = this.#turning.then(async () => await this.#follow());
    });
    desk.first(async () => {
      const store = await openStore();
      if (!store) {
        this.#stayOut("none", "This browser cannot remember files");
        return;
      }
      const { soon, turn } = askForTurn(last);
      if (await soon) {
        await this.#begin(store, "from last time");
        return;
      }
      this.#stayOut("elsewhere", this.wanted ? "Open in another tab: files here are remembered once it is closed" : "");
      turn.then(() => {
        desk.first(async () => this.#begin(store, "from the other tab"));
      });
    });
  }

  async #begin(store: Store, whence: string): Promise<void> {
    this.#store = store;
    this.state = "starting";
    await this.#do(async () => {
      const { wanted } = this;
      try {
        if (wanted) {
          await this.#restore(store, whence);
        } else {
          await store.clear();
        }
        this.state = wanted ? "on" : "off";
      } catch (error) {
        // They may be there still.
        this.holds = true;
        this.#stayOut("none", this.isNewer ? "" : "This browser cannot remember files");
        desk.refuse(wanted ? "Cannot bring back your files" : STILL_THERE, reasonOf(error));
      }
    });
    // It may have been switched meanwhile. Not waited for, as that waits for the desk, which waits for this.
    this.#turning = this.#turning.then(async () => await this.#follow());
  }

  #stayOut(state: "elsewhere" | "none", note: string): void {
    this.state = state;
    if (note !== "") {
      desk.note = note;
    }
  }

  async #restore(store: Store, whence: string): Promise<void> {
    const packed = await store.read();
    if (packed === null) {
      await store.clear();
      return;
    }
    this.isNewer = isNewer(packed);
    if (this.isNewer) {
      throw new Error("They are from a newer version of this page. Reload for that version.");
    }
    const restored = await unpack(packed, store.get);
    if (!restored) {
      await store.clear();
    }
    const { files, lost, rows } = restored ?? { files: [], lost: [], rows: new Map<string, number>() };
    if (!restored) {
      desk.refuse(
        "Your files from last time cannot be read",
        "What was remembered is damaged or from another version.",
      );
    } else if (lost.length > 0) {
      desk.refuse(`Cannot bring back ${LIST.format(lost)}`, "What was remembered is damaged or gone.");
    }
    if (files.length > 0) {
      const [first] = files;
      const what = files.length === 1 && first ? first.name : counted(files.length, "file");
      const verb = whence === "from last time" ? "Restored" : "Brought in";
      desk.restore(files, rows, `${verb} ${what} ${whence}`);
      if (lost.length === 0 && desk.files.length === files.length) {
        this.#written = writtenNow();
      }
    }
    if (lost.length > 0) {
      this.#written = nothingWritten();
    }
    for (const source of files.flatMap(sourcesOf)) {
      this.#kept.add(source.id);
      if (source.kind === "pdf" && source.seal) {
        this.#kept.add(source.seal.id);
      }
    }
    await this.#tidy(store);
    // Not waited for.
    this.#learn([...new Set(files.flatMap(sourcesOf))].filter((source) => source.kind === "pdf"));
  }

  /** Learns of the forms of `sources`, one at a time, so that a write waits for one at most. */
  #learn([source, ...rest]: readonly PdfSource[]): void {
    if (source) {
      this.#do(async () => {
        await learnForm(source);
        this.#learn(rest);
      });
    }
  }

  /**
   * Writes the desk, at once, as a page being closed finishes no write; changes meanwhile are written together after.
   * Call it whenever that changes.
   */
  changed(): void {
    const on = this.state === "on";
    // Not read here, as an effect that calls this would run again once it is written.
    this.#pending = on;
    if (on && !this.#waiting) {
      this.#waiting = true;
      this.#do(async (store) => {
        this.#waiting = false;
        await this.#save(store);
        this.#pending = this.#waiting;
      });
    }
  }

  /** Waits until what is on the desk is written, as far as it can be. */
  async written(): Promise<void> {
    await this.#work;
    if (this.#pending) {
      await this.written();
    }
  }

  /** Runs `task` after those before, if there is a store. */
  #do(task: (store: Store) => Promise<void>): Promise<void> {
    const store = this.#store;
    if (store) {
      this.#work = this.#work.then(async () => task(store));
    }
    return this.#work;
  }

  /** The text last, as it says what else there is: until then what was kept before is whole. */
  async #save(store: Store): Promise<void> {
    if (this.state !== "on") {
      return;
    }
    const now = writtenNow();
    const { files, forms, reports, rows } = now;
    const last = this.#written;
    if (files === last.files && forms === last.forms && reports === last.reports && rows === last.rows) {
      this.#recover();
      return;
    }
    for (const source of new Set(files.flatMap(sourcesOf))) {
      await this.#put(store, source);
    }
    const sealers = new Map(files.map((file) => [file, sealerOf(file)]));
    await this.#sealAll(store, sealers);
    const whole = files.filter(
      (file) => !this.unkept.has(file.id) && sourcesOf(file).every(({ id }) => this.#kept.has(id)),
    );
    const text = whole.length > 0 ? pack(whole, rows, sealers) : null;
    try {
      await this.#inRoom(store, async () => await store.write(text));
      this.#written = now;
      this.#recover();
      await this.#tidy(store);
      await this.#hide(store, files);
    } catch (error) {
      if (this.#failing === null) {
        this.#failing = reasonOf(error);
        desk.refuse("Your last changes are not remembered", this.#failing, undefined, ABOUT);
      }
    }
    this.#tellMissing();
  }

  /** Takes back that the last changes are not remembered. */
  #recover(): void {
    if (this.#failing !== null) {
      this.#failing = null;
      // Told of again, if they are still.
      this.#missed = "";
      toast.dismiss(ABOUT);
    }
  }

  /** Deletes the bytes that neither the page nor undo needs. */
  async #tidy(store: Store): Promise<void> {
    const seals = [...desk.sources()].flatMap((source) => (source.kind === "pdf" && source.seal ? [source.seal] : []));
    const needed = new Set([...desk.sources(), ...seals].map(({ id }) => id));
    for (const id of this.#kept) {
      if (!needed.has(id)) {
        this.#kept.delete(id);
      }
    }
    await store.keep(this.#kept);
    this.holds = this.#kept.size > 0;
  }

  /** Deletes also what only undo needs, which is read into memory first; gives whether anything was. */
  async #makeRoom(store: Store): Promise<boolean> {
    const { size } = this.#kept;
    await this.#tidy(store);
    await this.#takeOff(store, this.#spare(desk.files));
    return this.#kept.size < size;
  }

  /** While one of `files`, which were written, takes a password, deletes also what only undo needs that takes none. */
  async #hide(store: Store, files: typeof desk.files): Promise<void> {
    if (files.flatMap(sourcesOf).some(takesPassword)) {
      const spare = this.#spare([...files, ...desk.files]);
      await this.#takeOff(
        store,
        spare.filter((source) => source.kind !== "blank" && !takesPassword(source)),
      );
    }
  }

  /** What is on the device that none of `files` needs. */
  #spare(files: typeof desk.files): Source[] {
    const here = new Set(files.flatMap(sourcesOf));
    return [...desk.sources()].filter((source) => this.#kept.has(source.id) && !here.has(source));
  }

  /** Deletes `sources`, which are read into memory first. */
  async #takeOff(store: Store, sources: readonly Source[]): Promise<void> {
    if (sources.length === 0) {
      return;
    }
    await Promise.all(sources.map(takeOff));
    await still();
    for (const source of sources) {
      this.#kept.delete(source.id);
      if (source.kind === "pdf" && source.seal) {
        this.#kept.delete(source.seal.id);
      }
    }
    await store.keep(this.#kept);
  }

  /** What `task`, which writes, gives; if there is no room, once more after making some. */
  async #inRoom<T>(store: Store, task: () => Promise<T>): Promise<T> {
    try {
      return await task();
    } catch (error) {
      if (!(isFull(error) && (await this.#makeRoom(store)))) {
        throw error;
      }
      return await task();
    }
  }

  /** Says once which files are not remembered, for as long as that is so. */
  #tellMissing(): void {
    const names = desk.files.filter((file) => this.misses(file)).map(({ name }) => name);
    const told = names.join("/");
    if (told === this.#missed) {
      return;
    }
    this.#missed = told;
    const [only] = names;
    if (only === undefined) {
      if (this.#failing === null) {
        toast.dismiss(ABOUT);
      }
      return;
    }
    const title = names.length === 1 ? `${only} is not remembered` : `${names.length} files are not remembered`;
    desk.refuse(title, `${this.missing} Download what you need before you close this page.`, undefined, ABOUT);
  }

  /** Keeps `source`; one that there was no room for is tried again once there may be. */
  async #put(store: Store, source: Source): Promise<void> {
    if (source.kind === "blank") {
      this.#kept.add(source.id);
      return;
    }
    if (
      this.#kept.has(source.id) ||
      (this.unkept.has(source.id) && !(await hasRoom(source.blob.size)) && !(await this.#makeRoom(store)))
    ) {
      return;
    }
    try {
      source.blob = await this.#inRoom(store, async () => await store.put(source.id, source.blob));
      this.holds = true;
      this.#kept.add(source.id);
      this.unkept = new Map([...this.unkept].filter(([id]) => id !== source.id));
    } catch (error) {
      this.unkept = new Map([...this.unkept, [source.id, reasonOf(error)]]);
    }
  }

  /** Keeps what was typed into files that a password protects, by the PDF that `sealers` has for each. */
  async #sealAll(store: Store, sealers: ReadonlyMap<DeskFile, PdfSource | null>): Promise<void> {
    const failed = new Map<string, string>();
    const files = [...sealers.keys()];
    const asking = files.flatMap(sourcesOf).filter((source) => source.kind === "pdf");
    for (const source of new Set(asking.filter(({ asks }) => asks))) {
      const typed = files.filter((file) => sealers.get(file) === source);
      try {
        if (typed.length > 0) {
          await this.#seal(store, source, packAllTyped(typed));
        } else if (source.password !== undefined && files.every((file) => file.sealed?.source !== source.id)) {
          source.seal = null;
        } else {
          await this.#putSeal(store, source);
        }
      } catch (error) {
        for (const { id } of typed) {
          failed.set(id, reasonOf(error));
        }
      }
    }
    if (this.unkept.size + failed.size > 0) {
      const sources = new Set([...desk.sources()].map(({ id }) => id));
      this.unkept = new Map([...[...this.unkept].filter(([id]) => sources.has(id)), ...failed]);
    }
  }

  async #seal(store: Store, source: PdfSource, text: string): Promise<void> {
    if (source.seal?.text !== text) {
      source.seal = { blob: await sealed(source, text), id: newId(), text };
    }
    await this.#putSeal(store, source);
  }

  async #putSeal(store: Store, source: PdfSource): Promise<void> {
    const { seal } = source;
    if (seal && !this.#kept.has(seal.id)) {
      source.seal = { ...seal, blob: await this.#inRoom(store, async () => await store.put(seal.id, seal.blob)) };
      this.#kept.add(seal.id);
    }
  }

  /** Deletes all that is on the device, which nothing may read. */
  async #wipe(store: Store): Promise<void> {
    // First, so that if it fails halfway all is written again.
    this.#kept.clear();
    this.#written = nothingWritten();
    await store.clear();
    this.isNewer = false;
    this.unkept = new Map();
    this.#recover();
    this.#tellMissing();
    this.holds = false;
    if (this.state === "none") {
      // What could not be read is gone.
      this.state = this.wanted ? "on" : "off";
    }
  }

  /** Runs `task`, with `failed` for the title if it fails. */
  async #exclusively(failed: string, task: (store: Store) => Promise<void>): Promise<void> {
    this.busy = true;
    await this.#do(async (store) => {
      try {
        await task(store);
      } catch (error) {
        desk.refuse(failed, reasonOf(error));
      }
    });
    this.busy = false;
  }

  /** Whether to keep the desk from now on, in every tab. */
  turn(on: boolean): void {
    preference.set(on ? "on" : "off");
  }

  /** Does what is wanted; without, what is kept is deleted, and the desk stays while the page is open. */
  async #follow(): Promise<void> {
    if (this.wanted && this.state === "off") {
      this.state = "on";
    }
    if (this.wanted || !(this.state === "on" || this.holds)) {
      return;
    }
    await this.#exclusively(STILL_THERE, async (store) => {
      await Promise.all([...desk.sources()].filter(({ id }) => this.#kept.has(id)).map(takeOff));
      // What is read from now on is in memory.
      await still();
      if (this.wanted) {
        return;
      }
      await this.#wipe(store);
      this.state = "off";
    });
    if (this.state === "on" && !this.wanted) {
      preference.set("on");
      this.changed();
    }
  }

  /** Takes everything off the desk and off the device, for good; there what is of a newer version stays. */
  async clear(): Promise<void> {
    desk.happened = { kind: "delete" };
    desk.clear("All files removed");
    await this.#exclusively(STILL_THERE, async (store) => {
      await still();
      if (!this.isNewer) {
        await this.#wipe(store);
      }
    });
  }
}

// One for the page, as the desk.
export const keeper = new Keeper();
