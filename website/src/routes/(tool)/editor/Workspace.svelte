<script lang="ts">
import { announce } from "@ui-sdk/core";
import { matchesShortcut } from "@ui-sdk/core/shortcuts";
import { Button } from "@ui-sdk/svelte/button";
import { DialogClose, DialogTitle } from "@ui-sdk/svelte/dialog";
import {
  createDrawerController,
  Drawer,
  DrawerBackdrop,
  DrawerClose,
  DrawerContent,
  DrawerTitle,
} from "@ui-sdk/svelte/drawer";
import { createFileInputController, FileInput, FileInputDropzone } from "@ui-sdk/svelte/file-input";
import { Progress, ProgressIndicator, ProgressTrack } from "@ui-sdk/svelte/progress";
import { Toolbar, ToolbarGroup } from "@ui-sdk/svelte/toolbar";
import { Tooltip, TooltipContent, TooltipTrigger } from "@ui-sdk/svelte/tooltip";
import { onDestroy, tick, untrack } from "svelte";
import { MediaQuery } from "svelte/reactivity";
import Key from "../console/Key.svelte";
import { desk } from "../desk/desk.svelte.ts";
import { type DeskFile, pdfsOf, sizeOf } from "../desk/file.ts";
import { counted } from "../desk/names.ts";
import { lostOf } from "../desk/outline.ts";
import type { Job } from "../job.svelte.ts";
import { plainly, type Size } from "../library.ts";
import FileSelect from "../parts/FileSelect.svelte";
import Icon from "../parts/Icon.svelte";
import { namesOf } from "../parts/text.ts";
import { onlyAdds } from "./adds.ts";
import Board from "./Board.svelte";
import { createBoardController, ZOOM_STEP, type Zoom } from "./board.ts";
import EditList from "./EditList.svelte";
import { isOnText } from "./edits.ts";
import Filmstrip from "./Filmstrip.svelte";
import { boundsOf, type Point } from "./geometry.ts";
import Leave from "./Leave.svelte";
import { applied, readStamp } from "./pdf.ts";
import Repeat from "./Repeat.svelte";
import { type Edit, type Listed, type Mark, PUTS, type Session } from "./session.svelte.ts";
import { LATER, TOOLS } from "./tools.ts";
import ZoomField from "./Zoom.svelte";

interface Props {
  close: () => void;
  session: Session;
}

/** Of a box added by key, in points. */
const ADDED: Size = { height: 24, width: 120 };
/** The same of a shape. */
const SHAPE: Size = { height: 80, width: 120 };
const CORNER: Point = { x: 0, y: 0 };
/** The most of a page's side that an image added takes, and points per pixel of a small one: 96 to the inch. */
const [SHARE, POINTS] = [0.5, 0.75];
/** What Apply does and did where all edits are of a kind; for several, as for an image. */
const WORDS = {
  box: ["Redacting", "redacted"],
  crop: ["Cropping", "cropped"],
  image: ["Applying edits", "edited"],
  whole: ["Removing crops", "uncropped"],
} as const;
/** How long what just happened shows, in milliseconds. */
const SAID = 6000;
const LIST = new Intl.ListFormat("en");
/** Where each key turns to, from page `at` of `count`. */
const TURNS: Readonly<Record<string, (at: number, count: number) => number>> = {
  ArrowLeft: (at) => at - 1,
  ArrowRight: (at) => at + 1,
  End: (_, count) => count - 1,
  Home: () => 0,
  PageDown: (at) => at + 1,
  PageUp: (at) => at - 1,
};

/** What the tools do on a page, for when their help is in the sheet. */
const HINTS: Partial<Readonly<Record<Session["mode"], string>>> = {
  draw: "Drag on the page to draw",
  highlight: "Drag over text to mark it",
  link: "Drag a box where the link goes",
  note: "Press the page to place a note",
  redact: "Drag over what is to be removed",
  retype: "Press a paragraph to edit it",
  text: "Press the page to place text",
};
const PUT: Partial<Readonly<Record<Session["mode"], Edit["kind"]>>> = PUTS;

const { close, session }: Props = $props();
const hint = $props.id();
const board = createBoardController();
const stamps = createFileInputController();
const sheet = createDrawerController();
const coarse = new MediaQuery("pointer: coarse", false);
const [narrow, low] = [new MediaQuery("width < 48rem", false), new MediaQuery("height < 30rem", false)];
/** Room for the edits beside the page; else they are in a sheet. */
const wide = $derived(!(narrow.current || low.current));
/** The keys for the page are under it. */
const tall = $derived(narrow.current && !low.current);
/** Null until the page is laid out. */
let zoom: Zoom | null = $state.raw(null);
/** Whether the page shows larger than it is ever drawn. */
let blurred = $state(false);
let question: ReturnType<typeof Leave> | undefined = $state.raw();
let repeating: ReturnType<typeof Repeat> | undefined = $state.raw();
let addKey: HTMLElement | undefined;
/** The job of this dialog. */
let own: Job | null = null;

const pages = $derived(session.file?.pages ?? []);
const total = $derived(pages.length);
const edited = $derived(new Set([...session.edits, ...session.amended].flatMap(({ page }) => page ?? [])));
/** Whether the file shown has comments, whichever page they are on: the page is to keep its size. */
const commented = $derived(session.notes.some(({ file, note }) => file === session.file && note.kind !== "Link"));
const listing = $derived(session.mode !== "hand" || session.count > 0 || commented || session.unnoted);
/** What to do with the tool in hand, until that was done once. */
const guide = $derived.by(() => {
  const { mode, placed, textHere, wordsHere } = session;
  const [next, kind] = [HINTS[mode], PUT[mode]];
  if (wide || next === undefined || kind === undefined || placed.has(kind)) {
    return null;
  }
  const why = mode === "highlight" ? wordsHere?.why : mode === "retype" ? textHere?.why : null;
  if (why) {
    return why;
  }
  return coarse.current ? next.replace("Press", "Tap") : next;
});
const busy = $derived(desk.job ? `Busy: ${desk.job.label}` : null);
/** Why Apply cannot run. */
const blocked = $derived.by(() => {
  if (session.unread.length > 0) {
    return "Reading the marks already in the file";
  }
  if (session.unmeasured.length > 0) {
    return "Measuring the pages";
  }
  return session.due.length === 0 ? "Nothing to apply" : (session.problem ?? busy);
});

$effect(() => {
  for (const source of session.unread) {
    session.read(source);
  }
  for (const source of session.unmeasured) {
    session.measure(source);
  }
});

$effect(() => session.lookUp());

/** Brings the first place pointed out into view, once the page is laid out. */
$effect(() => {
  const [first] = session.pointed;
  if (first && zoom) {
    untrack(() => board.show(first));
  }
});

$effect(() => {
  // What is asked for is typed in the sheet, if that is where it is; a row can wait, as the sheet hides the page.
  if (session.asked !== null && !session.asksRow && !wide) {
    untrack(() => sheet.open());
  }
});

$effect(() => {
  // Files may finish opening meanwhile.
  if (desk.files) {
    untrack(() => session.follow());
  }
});

$effect(() => {
  const timer =
    session.said &&
    setTimeout(() => {
      session.said = "";
    }, SAID);
  return () => clearTimeout(timer || undefined);
});

onDestroy(() => own?.cancel());

/** Fits the page as the edits come beside it or go, not a frame later: a press in between would miss. */
function refitted(_beside: boolean): () => void {
  return () => board.refit();
}

/** What is typed in already, as the sheet opens for it. */
function typing(): HTMLElement | null {
  const { activeElement } = document;
  return activeElement?.closest(".editor-sheet") ? (activeElement as HTMLElement) : null;
}

/** Closes the sheet of edits, if there is one. */
function closeSheet(): void {
  if (!wide) {
    sheet.close();
  }
}

/** Focuses the page if what had the focus is gone. */
async function refocus(): Promise<void> {
  await tick();
  const { activeElement } = document;
  if (!activeElement || activeElement.matches("body, .editor")) {
    document.querySelector<HTMLElement>(".board-page")?.focus();
  }
}

/** Puts every edit on its page, as one step of the files; gives whether it did. */
async function apply(): Promise<boolean> {
  const { due, listed } = session;
  const traced: DeskFile[] = [];
  const work = new Map(
    due.map((file) => [
      file,
      {
        adds: onlyAdds(session, file),
        edits: listed.filter((edit) => edit.file === file),
        fields: session.fieldsOf(file),
        notes: session.notesOf(file),
        onTraced: () => traced.push(file),
        redactions: session.redactionsIn(file),
      },
    ]),
  );
  const kinds = new Set(listed.map(({ kind }) => kind));
  if ([...work.values()].some(({ redactions }) => redactions.length > 0)) {
    kinds.add("box");
  }
  const [only = "image"] = session.amended.length > 0 ? [] : kinds;
  const hides = listed.some((edit) => edit.kind === "crop" && !session.isWhole(edit));
  const all = kinds.size === 1 && (only === "box" || only === "crop") ? only : "image";
  const [label, did] = WORDS[all === "crop" && !hides ? "whole" : all];
  const lost = due.flatMap((file) => {
    const its = lostOf(file);
    return its.length === 0 ? [] : [`${file.name} lost its ${LIST.format(its)}.`];
  });
  const without = [...new Set(due.flatMap(lostOf))];
  const signed = due.filter((file) => !onlyAdds(session, file) && pdfsOf(file).some((source) => source.signed));
  let done = false;
  let cancelled = false;
  closeSheet();
  session.applying = true;
  session.said = "";
  // The display is out of reach behind the dialog.
  announce(label);
  await desk.run(label, async (job) => {
    own = job;
    job.signal.addEventListener("abort", () => {
      cancelled = true;
    });
    const made = new Map<DeskFile, DeskFile[]>();
    for (const [index, [file, its]] of [...work].entries()) {
      made.set(file, [await applied(job, file, its, [2 * index, 2 * due.length])]);
    }
    // Throws once cancelled.
    job.step(1, 1);
    const [first] = due;
    const what = due.length === 1 ? first?.name : counted(due.length, "file");
    const less = without.length === 0 ? "" : `, without ${LIST.format(without)}`;
    desk.swap(made, `${what} ${did}${less}`);
    session.settle(
      listed,
      new Map(due.flatMap(({ pages: before }) => before.map((page) => [page.id, page]))),
      new Set(
        [...work].flatMap(([file, { redactions }]) => redactions.flatMap(({ index }) => file.pages[index]?.id ?? [])),
      ),
    );
    done = true;
  });
  own = null;
  session.applying = false;
  if (done) {
    const broken = signed.length > 0 ? [`The signatures of ${namesOf(signed)} are broken.`] : [];
    const hidden = hides ? ["What is outside a crop is hidden, not removed."] : [];
    const traces =
      traced.length > 0
        ? [`Replies to the annotations deleted, or their text, may still be in ${namesOf(traced)}.`]
        : [];
    session.said = ["Applied.", ...hidden, ...broken, ...traces, ...lost, "Undo brings the original back."].join(" ");
  } else if (cancelled) {
    session.said = "Cancelled. Nothing was changed.";
  } else {
    session.said = "";
  }
  await refocus();
  return done;
}

/** A point of what the board shows, from the top-left of the page. */
function located({ x, y }: Point): Point {
  return { x: x + (session.sheet?.x ?? 0), y: y + (session.sheet?.y ?? 0) };
}

/** Of `size` around `middle`, else the middle of what shows of the page, but on it, in whole points. */
function around(size: Size, page: Size, { x, y }: Point = located(board.middle())): Size & Point {
  const [height, width] = [Math.min(size.height, page.height), Math.min(size.width, page.width)];
  return {
    height,
    width,
    x: Math.max(0, Math.min(Math.round(x - width / 2), page.width - width)),
    y: Math.max(0, Math.min(Math.round(y - height / 2), page.height - height)),
  };
}

/** Adds what the tool in hand puts on the page, in the middle of what shows of it. */
function add(): void {
  closeSheet();
  const { mode, ref } = session;
  if (!ref) {
    return;
  }
  if (mode === "highlight" || mode === "note" || mode === "text") {
    session.place(located(board.middle()));
    return;
  }
  const box = around(mode === "draw" ? SHAPE : ADDED, sizeOf(ref));
  if (mode === "draw") {
    const { looks } = session;
    const points = looks.shape.shape === "line" ? [CORNER, { x: 1, y: 1 }] : [];
    session.add(session.page, box, { ...looks.shape, kind: "shape", points });
  } else if (mode === "link") {
    session.add(session.page, box, { address: "", kind: "link", leads: null });
  } else {
    session.add(session.page, box);
  }
}

/** Puts the image in `file` on the page shown, around `middle` if given. */
async function addImage(file: File, middle?: Point): Promise<void> {
  const { page, ref } = session;
  if (!ref) {
    return;
  }
  if (session.applying) {
    session.said = `${file.name} not added: still applying.`;
    return;
  }
  try {
    const image = await readStamp(file);
    const [size = ADDED] = image.sizes;
    const room = sizeOf(ref);
    const at = middle ?? located(board.middle());
    if (session.mode === "crop") {
      session.use("hand");
    }
    const scale = Math.min(POINTS, (SHARE * room.width) / size.width, (SHARE * room.height) / size.height);
    session.add(page, around({ height: size.height * scale, width: size.width * scale }, room, at), {
      image,
      kind: "image",
    });
  } catch (error) {
    desk.refuse(`Cannot add ${file.name}`, plainly(error));
  }
}

function added({ clientX: x, clientY: y }: DragEvent): Point | undefined {
  const at = board.find({ x, y });
  return at ? located(at) : undefined;
}

/** Removes an edit of the page shown and focuses the one before it. */
function removeShown(id: string): void {
  if (session.mode === "crop") {
    // What the page shows now stays there, to change.
    session.remove(id);
    return;
  }
  if (session.paragraphs.some((paragraph) => paragraph.id === id)) {
    // It stays, as it was.
    session.remove(id);
    return;
  }
  const held = [...session.notesHere, ...(session.fieldsHere ?? [])].find((one) => one.id === id);
  const ids = Object.keys(session.boxes);
  const next = ids[ids.indexOf(id) - 1] ?? ids[ids.indexOf(id) + 1];
  if (next !== undefined) {
    session.wanted = next;
  } else if (addKey?.isConnected) {
    addKey.focus();
  } else {
    document.querySelector<HTMLElement>(".board-page")?.focus();
  }
  if (held) {
    session.amend(held, null);
  } else {
    session.remove(id);
  }
}

/** Shows what a file has already and has it typed in. */
/** Has what is on the page under `id` typed in, if anything is. */
function open(id: string): void {
  const held = [...session.notesHere, ...(session.fieldsHere ?? [])].find((one) => one.id === id);
  if (held) {
    session.ask(held);
  } else {
    session.open(id);
  }
}

function reveal(edit: Listed): void {
  closeSheet();
  session.reveal(edit);
}

async function point(mark: Mark): Promise<void> {
  closeSheet();
  session.point(mark);
  await tick();
  board.show(boundsOf(mark.areas.flat()));
}

async function deletePage(): Promise<void> {
  const { file } = session;
  if (session.deletePage()) {
    await refocus();
    return;
  }
  if (session.count > 0 && !(await settled())) {
    undo();
    return;
  }
  desk.note = `${file?.name} removed. Undo brings it back`;
  close();
}

function undo(): void {
  session.undo();
  refocus();
}

function redo(): void {
  session.redo();
  refocus();
}

/** Why a step cannot be taken back or again. */
function unready(can: boolean, none: string): string | null {
  return busy ?? (can ? null : none);
}

/** Runs the command `event` is a shortcut for; gives whether it is one. */
function command(event: KeyboardEvent): boolean {
  if (matchesShortcut(event, "mod+z")) {
    if (busy === null) {
      undo();
    }
  } else if (matchesShortcut(event, "mod+shift+z") || matchesShortcut(event, "mod+y")) {
    if (busy === null) {
      redo();
    }
  } else if (matchesShortcut(event, "mod+d")) {
    const { applying, chosen } = session;
    if (chosen && chosen.kind !== "crop" && !isOnText(chosen) && !applying) {
      session.duplicate(chosen);
    }
  } else {
    return false;
  }
  event.preventDefault();
  return true;
}

/** Whether `target` takes keys itself, `selector` or a dialog over this one. */
function takesKeys(target: EventTarget | null, selector: string): boolean {
  return (
    target instanceof Element &&
    (target.closest(selector) !== null ||
      target.closest("[role=dialog], [role=alertdialog]")?.classList.contains("editor") !== true)
  );
}

/** Zooms, pans, turns pages or runs a command, unless what has the focus used the key or a drag is under way. */
export function press(event: KeyboardEvent): void {
  if (event.defaultPrevented || takesKeys(event.target, "input, textarea") || board.held() || command(event)) {
    return;
  }
  if (takesKeys(event.target, "[role=combobox]") || board.keydown(event)) {
    return;
  }
  const target = TURNS[event.key];
  if (target && !(event.altKey || event.ctrlKey || event.metaKey || event.shiftKey)) {
    event.preventDefault();
    session.turnTo(target(session.index, total));
  }
}

/** Whether it may close, asked for by Escape or not; null for yes, at once. */
export function leave(escaped: boolean): Promise<boolean> | null {
  if (session.applying) {
    session.said = "Still applying. Cancel stops it.";
    return Promise.resolve(false);
  }
  if (board.held()) {
    return Promise.resolve(false);
  }
  if (escaped && (session.selected ?? session.marked) !== null) {
    if (document.activeElement?.closest(".board-page")) {
      document.querySelector<HTMLElement>(".board-page")?.focus();
    }
    session.selected = null;
    session.marked = null;
    return Promise.resolve(false);
  }
  return session.count === 0 ? null : settled();
}

/** Asks what becomes of the edits, and does that; gives whether none is left. */
async function settled(): Promise<boolean> {
  const answer = await question?.ask();
  if (answer === "apply") {
    return await apply();
  }
  if (answer === "discard") {
    session.clear();
  }
  return answer === "discard";
}
</script>

{#snippet list()}
  <EditList
    addKey={(key) => {
      addKey = key;
    }}
    {blocked}
    {hint}
    onAdd={add}
    onApply={apply}
    onAsk={(held) => session.ask(held)}
    onPoint={point}
    onRepeat={(edit) => repeating?.ask(edit)}
    onReveal={reveal}
    {session}
  />
{/snippet}

{#snippet view()}
  <Toolbar class="editor-view" aria-label="Page and zoom">
    <Key
      blocked={session.index === 0 ? "This is the first page" : null}
      icon="previous"
      label="Previous page"
      onclick={() => session.turnTo(session.index - 1)}
    />
    <Key
      blocked={session.index === total - 1 ? "This is the last page" : null}
      icon="later"
      label="Next page"
      onclick={() => session.turnTo(session.index + 1)}
    />
    <span class="editor-gap"></span>
    <Key
      blocked={zoom && zoom.zoom <= zoom.range[0] ? "It cannot be smaller" : null}
      icon="zoom-out"
      label="Zoom out"
      onclick={() => board.zoomBy(1 / ZOOM_STEP)}
    />
    <!-- Not before: it takes a value that changes as it starts for one typed. -->
    {#if zoom}
      <ZoomField onZoom={(to) => board.zoomTo(to)} {zoom} />
    {/if}
    <Key
      blocked={zoom && zoom.zoom >= zoom.range[1] ? "It cannot be larger" : null}
      icon="zoom-in"
      label="Zoom in"
      onclick={() => board.zoomBy(ZOOM_STEP)}
    />
    <Key icon="fit-page" label="Fit page" onclick={() => board.fit("page")} pressed={zoom?.fit === "page"} />
    <Key icon="fit-width" label="Fit width" onclick={() => board.fit("width")} pressed={zoom?.fit === "width"} />
  </Toolbar>
{/snippet}

{#snippet everything()}
  <header class="editor-header" data-several={desk.open.length > 1 ? "" : undefined}>
    <DialogTitle class="editor-title">{session.file?.name}</DialogTitle>
    <span class="editor-count">Page {session.index + 1} of {total}</span>
    <FileSelect
      files={desk.open}
      value={session.file?.id ?? ""}
      onPick={(id) => {
        const [first] = desk.open.find((file) => file.id === id)?.pages ?? [];
        if (first) {
          session.show(first.id);
        }
      }}
    />
    <Toolbar class="editor-view" aria-label="Undo and redo">
      <Key
        blocked={unready(session.canUndo, "Nothing to undo")}
        icon="undo"
        label="Undo"
        onclick={undo}
        shortcut="mod+z"
      />
      <Key
        blocked={unready(session.canRedo, "Nothing to redo")}
        icon="redo"
        label="Redo"
        onclick={redo}
        shortcut="mod+shift+z"
      />
    </Toolbar>
    {#if !tall}
      {@render view()}
    {/if}
    <Tooltip type="label">
      <TooltipTrigger aria-label="Close">
        {#snippet render({ props })}
          <DialogClose {...props}><Icon name="close" /></DialogClose>
        {/snippet}
      </TooltipTrigger>
      <TooltipContent>Close</TooltipContent>
    </Tooltip>
  </header>
  <Toolbar class="editor-tools" aria-label="Tools" orientation={tall ? "horizontal" : "vertical"}>
    <ToolbarGroup class="editor-keys" aria-label="Edit">
      {#each TOOLS as { hint, icon, label, legend, mode } (mode)}
        <Key {hint} {icon} {label} {legend} onclick={() => session.use(mode)} pressed={session.mode === mode} />
      {/each}
      <Key
        blocked={session.applying ? busy : null}
        hint="Put a JPEG or PNG on the page"
        icon="image"
        label="Add image"
        legend="Image"
        onclick={() => stamps.open()}
      />
    </ToolbarGroup>
    <ToolbarGroup class="editor-keys" aria-label="Page">
      <Key
        blocked={busy}
        icon="rotate-left"
        label="Rotate left"
        legend="Rotate left"
        onclick={() => session.turn(-1)}
      />
      <Key
        blocked={busy}
        icon="rotate-right"
        label="Rotate right"
        legend="Rotate right"
        onclick={() => session.turn(1)}
      />
      <Key
        blocked={busy ?? (session.filled ? "Apply what is filled in first: the form goes with a page" : null)}
        hint="Undo brings it back"
        icon="delete"
        label="Delete page"
        legend="Delete"
        onclick={deletePage}
      />
    </ToolbarGroup>
    {#if !wide && listing}
      <Key
        icon="edits"
        label={`Edits, ${session.count}`}
        legend={`Edits ${session.count}`}
        onclick={() => sheet.open()}
        primary={session.count > 0}
      />
    {/if}
    <ToolbarGroup class="editor-keys editor-later" aria-label="Later">
      <span class="legend" aria-hidden="true">Later</span>
      {#each LATER as { icon, label, legend } (label)}
        <Key blocked="Not implemented yet" {icon} {label} {legend} />
      {/each}
    </ToolbarGroup>
  </Toolbar>
  <div class="editor-stage" inert={session.applying} {@attach refitted(wide && listing)}>
    {#if session.ref}
      <Board
        controller={board}
        describedby={wide && listing ? hint : undefined}
        onBlurred={(is) => {
          blurred = is;
        }}
        onOpen={open}
        onRemove={removeShown}
        onZoom={(now) => {
          zoom = now;
        }}
        page={session.ref}
        {session}
      />
    {/if}
    <p class="editor-drop">Drop to put it on the page</p>
  </div>
  <!-- Over the page, which keeps its size as this comes and goes. -->
  {#if desk.job}
    <div class="editor-status">
      <span>{desk.job.label}</span>
      <Progress aria-label={desk.job.label} max={1} value={desk.job.progress}>
        <ProgressTrack><ProgressIndicator /></ProgressTrack>
      </Progress>
      <Button onclick={() => desk.job?.cancel()}>Cancel</Button>
    </div>
  {/if}
  <div class="editor-line">
    <output class="editor-said">{session.said}</output>
    {#if guide !== null && session.said === ""}
      <p class="editor-hint">{guide}</p>
    {:else if blurred && session.said === ""}
      <p>The preview gets no sharper than this. The file may be sharper.</p>
    {/if}
  </div>
  {#if !low.current}
    <div class="editor-foot">
      {#if tall}
        {@render view()}
      {/if}
      {#if total > 1}
        <Filmstrip
          {edited}
          onShow={(id) => session.show(id)}
          onTurn={(by) => session.turnTo(session.index + by)}
          {pages}
          shown={session.page}
        />
      {/if}
    </div>
  {/if}
  {#if wide}
    {#if listing}
      <aside class="editor-side" aria-label="Edits">
        <h3 class="legend">Edits</h3>
        {@render list()}
      </aside>
    {/if}
  {:else}
    <Drawer controller={sheet}>
      <DrawerBackdrop />
      <DrawerContent class="editor-sheet" initialFocus={typing}>
        <header class="panel-header">
          <DrawerTitle>Edits</DrawerTitle>
          <DrawerClose aria-label="Close edits"><Icon name="close" /></DrawerClose>
        </header>
        {@render list()}
      </DrawerContent>
    </Drawer>
  {/if}
  <Leave bind:this={question} {blocked} count={session.count} paged={session.paged} />
  <Repeat bind:this={repeating} onRepeat={(edit, ids) => session.repeat(edit, ids)} />
{/snippet}

<FileInput
  accept={["image/jpeg", "image/png"]}
  announcement={() => null}
  class="editor-files"
  controller={stamps}
  onReject={(rejected) => {
    desk.refuse("Cannot add it to the page", `Not a JPEG or PNG: ${rejected.map(({ file }) => file.name).join(", ")}.`);
  }}
  onValueChange={(_, details) => {
    details.cancel();
    const { event } = details;
    const at = event instanceof DragEvent ? added(event) : undefined;
    for (const file of details.added) {
      addImage(file, at);
    }
  }}
  value={[]}
>
  <!-- The page behind takes files dragged over it too. -->
  <FileInputDropzone
    class="editor-grid"
    ondragenter={(event: DragEvent) => {
      desk.over = null;
      event.stopPropagation();
    }}
    ondragover={(event: DragEvent) => event.stopPropagation()}
    pasteTarget="document"
  >
    {@render everything()}
  </FileInputDropzone>
</FileInput>
