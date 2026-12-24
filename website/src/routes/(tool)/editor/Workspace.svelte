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
import Board from "./Board.svelte";
import { createBoardController, ZOOM_STEP, type Zoom } from "./board.ts";
import EditList from "./EditList.svelte";
import Filmstrip from "./Filmstrip.svelte";
import { boundsOf, type Point } from "./geometry.ts";
import Leave from "./Leave.svelte";
import { applied, readStamp } from "./pdf.ts";
import Repeat from "./Repeat.svelte";
import type { Listed, Mark, Session } from "./session.svelte.ts";
import { LATER } from "./tools.ts";
import ZoomField from "./Zoom.svelte";

interface Props {
  close: () => void;
  session: Session;
}

/** Of a box added by key, in points. */
const ADDED: Size = { height: 24, width: 120 };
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

const { close, session }: Props = $props();
const hint = $props.id();
const board = createBoardController();
const stamps = createFileInputController();
const sheet = createDrawerController();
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
const edited = $derived(new Set(session.edits.map(({ page }) => page)));
const listing = $derived(session.mode !== "hand" || session.edits.length > 0);
const busy = $derived(desk.job ? `Busy: ${desk.job.label}` : null);
/** Why Apply cannot run. */
const blocked = $derived.by(() => {
  if (session.unread.length > 0) {
    return "Reading the marks already in the file";
  }
  if (session.unmeasured.length > 0) {
    return "Measuring the pages";
  }
  return session.due.length === 0 ? "Nothing to apply" : busy;
});

$effect(() => {
  for (const source of session.unread) {
    session.read(source);
  }
  for (const source of session.unmeasured) {
    session.measure(source);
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
  const work = new Map(
    due.map((file) => [
      file,
      { edits: listed.filter((edit) => edit.file === file), redactions: session.redactionsIn(file) },
    ]),
  );
  const kinds = new Set(listed.map(({ kind }) => kind));
  if ([...work.values()].some(({ redactions }) => redactions.length > 0)) {
    kinds.add("box");
  }
  const [only] = kinds;
  const hides = listed.some((edit) => edit.kind === "crop" && !session.isWhole(edit));
  const all = kinds.size === 1 && only ? only : "image";
  const [label, did] = WORDS[all === "crop" && !hides ? "whole" : all];
  const lost = due.flatMap((file) => {
    const its = lostOf(file);
    return its.length === 0 ? [] : [`${file.name} lost its ${LIST.format(its)}.`];
  });
  const without = [...new Set(due.flatMap(lostOf))];
  const signed = due.filter((file) => pdfsOf(file).some((source) => source.signed));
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
    session.said = ["Applied.", ...hidden, ...broken, ...lost, "Undo brings the original back."].join(" ");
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

function addBox(): void {
  closeSheet();
  if (session.ref) {
    session.add(session.page, around(ADDED, sizeOf(session.ref)));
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
    session.add(page, around({ height: size.height * scale, width: size.width * scale }, room, at), image);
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
  const ids = session.shown.map((edit) => edit.id);
  const next = ids[ids.indexOf(id) - 1] ?? ids[ids.indexOf(id) + 1];
  if (next !== undefined) {
    session.wanted = next;
  } else if (addKey?.isConnected) {
    addKey.focus();
  } else {
    document.querySelector<HTMLElement>(".board-page")?.focus();
  }
  session.remove(id);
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
  if (session.edits.length > 0 && !(await settled())) {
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
    if (session.chosen && session.chosen.kind !== "crop" && !session.applying) {
      session.duplicate(session.chosen);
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
  if (event.defaultPrevented || takesKeys(event.target, "input") || board.held() || command(event)) {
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
  return session.edits.length === 0 ? null : settled();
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
    onAdd={addBox}
    onApply={apply}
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
      <Key
        hint="Move around the page"
        icon="hand"
        label="Hand"
        legend="Hand"
        onclick={() => {
          session.use("hand");
        }}
        pressed={session.mode === "hand"}
      />
      <Key
        hint="Draw boxes over what to remove"
        icon="redact"
        label="Redact"
        legend="Redact"
        onclick={() => {
          session.use("redact");
        }}
        pressed={session.mode === "redact"}
      />
      <Key
        hint="Choose what of the page shows"
        icon="crop"
        label="Crop"
        legend="Crop"
        onclick={() => session.use("crop")}
        pressed={session.mode === "crop"}
      />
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
        blocked={busy}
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
        label={`Edits, ${session.edits.length}`}
        legend={`Edits ${session.edits.length}`}
        onclick={() => sheet.open()}
        primary={session.edits.length > 0}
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
    {#if blurred && session.said === ""}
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
      <DrawerContent class="editor-sheet">
        <header class="panel-header">
          <DrawerTitle>Edits</DrawerTitle>
          <DrawerClose aria-label="Close edits"><Icon name="close" /></DrawerClose>
        </header>
        {@render list()}
      </DrawerContent>
    </Drawer>
  {/if}
  <Leave bind:this={question} {blocked} count={session.edits.length} paged={session.paged} />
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
