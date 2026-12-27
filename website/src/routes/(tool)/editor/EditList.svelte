<script lang="ts">
import { Button } from "@ui-sdk/svelte/button";
import { MediaQuery } from "svelte/reactivity";
import { desk } from "../desk/desk.svelte.ts";
import { type DeskFile, sizeOf } from "../desk/file.ts";
import { keeper } from "../desk/keep.svelte.ts";
import { lostOf } from "../desk/outline.ts";
import { lowered } from "../parts/annotations.ts";
import Icon from "../parts/Icon.svelte";
import { sizeText } from "../parts/papers.ts";
import SignatureNote from "../parts/SignatureNote.svelte";
import { onlyAdds } from "./adds.ts";
import { isAnnotation, isDrawn, isOnText } from "./edits.ts";
import Form from "./Form.svelte";
import { isOn, type SourceField, stateOf } from "./fields.ts";
import { sameSize } from "./geometry.ts";
import Look from "./Look.svelte";
import Notes from "./Notes.svelte";
import { fateOf, type HeldField, type HeldNote, type Listed, type Mark, type Session } from "./session.svelte.ts";
import Told from "./Told.svelte";

// What is on the pages until it is applied, for the side of the editor or its sheet.
interface Props {
  addKey: (key: HTMLElement) => void;
  /** Why Apply cannot run now; null if it can. */
  blocked: string | null;
  hint: string;
  onAdd: () => void;
  onApply: () => void;
  onAsk: (held: HeldField | HeldNote) => void;
  onPoint: (mark: Mark) => void;
  onRepeat: (edit: Listed) => void;
  onReveal: (edit: Listed) => void;
  session: Session;
}

const LIST = new Intl.ListFormat("en");

const { addKey, blocked, hint, onAdd, onApply, onAsk, onPoint, onRepeat, onReveal, session }: Props = $props();
let add: HTMLElement | undefined;
const coarse = new MediaQuery("pointer: coarse", false);
/** Why the edits cannot change. */
const busy = $derived(session.applying && desk.job ? `Busy: ${desk.job.label}` : null);
const redacts = $derived(
  session.mode === "redact" || session.marks.length > 0 || session.listed.some(({ kind }) => kind === "box"),
);
const crops = $derived(session.mode === "crop" || session.listed.some(({ kind }) => kind === "crop"));
const MOVES = "Drag what is on the page to move it, or by a corner to resize it.";
const PANS = "Hold Space to drag the page.";
/** Of a drag on the page and one of what is on it. */
const DRAGS: Readonly<Record<Session["mode"], readonly [string, string]>> = {
  crop: ["Drag a side or corner, or draw a crop on the page. Drag the crop to move it.", PANS],
  draw: [`Drag to draw. ${MOVES}`, PANS],
  forms: ["Press a field on the page to fill it in here.", ""],
  hand: [MOVES, ""],
  highlight: ["Drag over text to mark its words.", PANS],
  link: [`Drag a box where the link goes. ${MOVES}`, PANS],
  note: ["Press the page where the note goes. Drag a note to move it.", PANS],
  redact: [`Drag to draw a box. ${MOVES}`, PANS],
  retype: ["Press a paragraph on the page to edit its text here.", ""],
  text: [`Press the page or drag a box where the text goes. ${MOVES}`, PANS],
};
/** What the key that adds without a pointer is called. */
const ADDS: Partial<Readonly<Record<Session["mode"], string>>> = {
  draw: "Add shape",
  highlight: "Mark a word",
  link: "Add link",
  note: "Add note",
  redact: "Add box",
  text: "Add text",
};
const drags = $derived(DRAGS[session.mode]);
const adds = $derived(ADDS[session.mode]);
const drawn = $derived(session.listed.some(isDrawn));
const annotated = $derived(session.listed.some(isAnnotation));
const losing = $derived(
  session.due.map((file) => ({ file, lost: lostOf(file) })).filter(({ lost }) => lost.length > 0),
);
const unchosen = $derived(
  busy ?? (session.chosen ? null : session.mode === "crop" ? "Crop the page first" : "Select an edit first"),
);
const marking = $derived(session.chosen && isOnText(session.chosen) ? "It stays on its words" : null);
/** Why nothing can be added by key. */
const unadded = $derived(
  busy ??
    (session.mode === "draw" && session.looks.shape.shape === "pen"
      ? "A pen line is drawn on the page"
      : session.mode === "highlight"
        ? session.wordsHere === undefined
          ? "Reading the text of the page"
          : session.wordsHere.why
        : null),
);
/** Why the crop of the page cannot go. */
const uncropped = $derived.by(() => {
  const { crop, ref, sheet } = session;
  if (!(ref && sheet)) {
    return "Measuring the pages";
  }
  return sameSize(sheet, crop?.box ?? sizeOf(ref)) ? "The whole page shows" : busy;
});

/** What `edit` says. */
function saying(edit: Listed): string | false {
  switch (edit.kind) {
    case "image":
      return edit.image.name;
    case "marking":
      return [edit.quote, edit.text].filter((part) => part !== "").join(": ");
    case "note":
    case "text":
      return edit.text;
    case "retype":
      return edit.text === "" ? "Emptied" : edit.text;
    case "link":
      return edit.leads === null
        ? edit.address
        : `To page ${edit.file.pages.findIndex(({ id }) => id === edit.leads) + 1}`;
    default:
      return false;
  }
}

/** What there is to know of `edit`. */
function told(edit: Listed): string {
  const { box, file, kind } = edit;
  const said = saying(edit);
  const parts = [
    said === "" ? "Empty" : said,
    kind === "crop" && (session.isWhole(edit) ? "Whole page" : `${sizeText(box)}, hides the rest`),
    session.isHidden(edit) && `Outside the crop: ${kind === "box" ? "still removed" : "hidden, not removed"}`,
    session.isOver(edit) && "Runs off the page",
    file !== session.file && file.name,
  ];
  return parts.filter((part) => typeof part === "string").join(" · ");
}

/** The fonts that what is typed in a paragraph brought in. */
function fontsOf(edit: Listed): readonly string[] {
  return edit.kind === "retype" ? (session.triedOf(edit)?.fonts ?? []) : [];
}

/** What becomes of `held`. */
function fate(held: HeldField | HeldNote): string {
  const { change, file } = held;
  const said =
    change === null
      ? `Deleted${"note" in held ? along(held) : ""}`
      : "field" in held && held.field.kind === "Checkbox"
        ? tickOf(held.field, change ?? "")
        : change === ""
          ? "field" in held && held.field.kind === "Radio"
            ? stateOf(change)
            : "Emptied"
          : change;
  return `${said}${other(file, " · ")}`;
}

/** What `value` makes of the checkbox `field`. */
function tickOf(field: SourceField, value: string): string {
  return isOn(field, value) ? (field.choices.length > 1 ? `Ticked ${stateOf(value)}` : "Ticked") : "Unticked";
}

/** What goes with `note`. */
function along({ note: { replies, repliesAll } }: HeldNote): string {
  const its = replies.length === 0 ? "" : ` with its ${replies.length === 1 ? "reply" : `${replies.length} replies`}`;
  return repliesAll ? its : `${its}. ${its === "" ? "Replies to it" : "Other replies"}, if any, stay`;
}

/** Names `file` if it is not the one shown. */
function other(file: DeskFile, before: string): string {
  return file === session.file ? "" : `${before}${file.name}`;
}

/** Focuses the last key of the entry beside that of `key`, which goes. */
function moveOn(key: HTMLElement): void {
  const entry = key.closest("li");
  const beside = entry?.nextElementSibling ?? entry?.previousElementSibling;
  const next =
    [...(beside?.querySelectorAll("button") ?? [])].at(-1) ??
    (add?.isConnected ? add : document.querySelector<HTMLElement>(".board-page"));
  next?.focus();
}

function remove(id: string, key: HTMLElement): void {
  moveOn(key);
  session.remove(id);
}

function putBack(held: HeldField | HeldNote, key: HTMLElement): void {
  moveOn(key);
  session.amend(held, undefined);
}
</script>

<div class="inputs stack" inert={session.applying}>
  <Look {session} />
  {#if session.mode === "forms"}
    <Form {busy} {session} />
  {:else if session.textHere?.why}
    <p class="hint">{session.textHere.why}</p>
  {/if}
  <Notes {busy} {onAsk} {session} />
</div>
{#if session.mode === "forms" || session.notesHere.length > 0}
  <h4 class="legend">Changes</h4>
{/if}
{#if session.listed.length + session.marks.length + session.amended.length > 0}
  <ul class="edits">
    {#each session.marks as mark (mark.id)}
      {const name = $derived(`mark ${mark.number}`)}
      <li>
        <Button
          class="edit-row"
          aria-current={session.marked === mark.id ? "true" : undefined}
          onclick={() => onPoint(mark)}
        >
          <span>Page {mark.index + 1}, {name}</span>
          <span class="hint">{fateOf(mark)}{other(mark.file, " · ")}</span>
        </Button>
        <Button
          aria-label={`${mark.left ? "Include" : "Leave out"} ${name} on page ${mark.index + 1}${other(mark.file, " of ")}`}
          disabled={busy !== null}
          focusableWhenDisabled
          onclick={() => session.leaveOut(mark, !mark.left)}
        >
          {mark.left ? "Include" : "Leave out"}
        </Button>
      </li>
    {/each}
    {#each session.listed as edit (edit.id)}
      {const name = $derived(edit.name.toLowerCase())}
      {const fonts = $derived(fontsOf(edit))}
      <li>
        <Button
          class="edit-row"
          aria-current={session.selected === edit.id ? "true" : undefined}
          onclick={() => onReveal(edit)}
        >
          <span>Page {edit.index + 1}, {name}</span>
          {#if told(edit)}
            <span class="hint">{told(edit)}</span>
          {/if}
          {#if fonts.length > 0}
            <span class="hint" data-font-changed>Font changed to {LIST.format(fonts)}</span>
          {/if}
        </Button>
        <Told
          blocked={busy}
          icon="close"
          label={`Remove ${name} on page ${edit.index + 1}${other(edit.file, " of ")}`}
          onclick={(event) => remove(edit.id, event.currentTarget as HTMLElement)}
          tip="Remove"
        />
      </li>
    {/each}
    {#each session.amended as held (held.id)}
      {const name = $derived("note" in held ? lowered(held.name) : held.name)}
      {const place = $derived(held.index === null ? "" : ` on page ${held.index + 1}`)}
      <li>
        <Button
          class="edit-row"
          aria-current={session.selected === held.id ? "true" : undefined}
          onclick={() => onAsk(held)}
        >
          <span>{held.index === null ? "" : `Page ${held.index + 1}, `}{name}</span>
          <span class="hint">{fate(held)}</span>
        </Button>
        <Told
          blocked={busy}
          icon="undo"
          label={`Put back ${name}${place}${other(held.file, " of ")}`}
          onclick={(event) => putBack(held, event.currentTarget as HTMLElement)}
          tip="Put back as it was"
        />
      </li>
    {/each}
  </ul>
{:else if session.unread.length === 0}
  <p class="empty">None yet.</p>
{/if}
{#if session.unread.length > 0}
  <p class="hint">Reading the marks already in the file…</p>
{/if}
{#if session.lacking}
  <p class="hint">Some annotations cannot be read; any that are redaction marks may still be applied.</p>
{/if}
<div class="actions">
  {#if adds !== undefined}
    <Told
      attach={(key) => {
        add = key;
        addKey(key);
      }}
      blocked={unadded}
      icon="add"
      onclick={onAdd}
    >
      {adds}
    </Told>
  {:else if session.mode === "crop"}
    <Told blocked={uncropped} icon="fit-page" onclick={() => session.showWhole()}>Show whole page</Told>
  {/if}
  {#if session.edits.length > 0}
    {#if session.mode !== "crop"}
      <Told
        blocked={unchosen ?? marking}
        icon="duplicate"
        onclick={() => session.chosen && session.duplicate(session.chosen)}
      >
        Duplicate
      </Told>
    {/if}
    <Told
      blocked={unchosen ??
        marking ??
        (session.file?.pages.length === 1 ? "The file has no other page" : null) ??
        (session.unmeasured.length > 0 ? "Measuring the pages" : null)}
      icon="spread"
      onclick={() => session.chosen && onRepeat(session.chosen)}
    >
      Repeat on pages…
    </Told>
  {/if}
  <Told
    blocked={busy ?? (session.count === 0 ? "Nothing to clear" : null)}
    icon="delete"
    onclick={() => session.clear()}
  >
    Clear all
  </Told>
</div>
<div class="help hint" id={hint}>
  {#if coarse.current}
    <p>{drags[0]} Two fingers move and zoom the page.</p>
  {:else}
    <p>{drags.join(" ")}</p>
    <p>
      Keyboard:
      {session.mode === "forms"
        ? "Tab goes from field to field."
        : session.mode === "retype"
          ? "Tab goes from paragraph to paragraph, Enter edits one."
          : session.mode === "highlight"
            ? "arrows move what is selected by a word, Shift and arrows lengthen or shorten it, Delete removes it."
            : "arrows move what is selected, Shift and arrows resize it, Delete removes it."}
      {session.mode === "crop" ? "Tab goes to its sides, which arrows move alone." : ""}
      + and − zoom, 0 is 100%.
    </p>
  {/if}
</div>
{#if crops}
  <p class="hint">A crop hides what is outside it, but leaves it in the file. Redact removes it.</p>
{/if}
{#if drawn}
  <p class="hint">Text, drawings and images become part of the page: once applied, only Undo takes them back.</p>
{/if}
{#if annotated}
  <p class="hint">
    Highlights, notes and links stay apart from the page: they can be changed or deleted later, here too.
  </p>
{/if}
{#if redacts}
  <p class="hint">
    Apply removes what is under the boxes from the file for good. How wide the removed text was can still be worked out.
    Bookmarks, details and attachments are not redacted.
    {#if keeper.state === "on"}
      Undo brings the original back until you close this page. This browser keeps it until you next open the site or
      remove all files.
    {:else}
      Undo brings the original back until you remove all files or close this page.
    {/if}
  </p>
{/if}
<div class="edits-end">
  <SignatureNote files={session.due} kept={session.due.filter((file) => onlyAdds(session, file))} />
  {#each losing as { file, lost } (file.id)}
    <p class="loses">
      <Icon name="warning" />
      <span>{file.name} loses its {LIST.format(lost)}, as its pages have changed.</span>
    </p>
  {/each}
  <Told {blocked} icon="check" onclick={onApply} primary>
    {session.due.length > 1 ? `Apply to ${session.due.length} files` : "Apply"}
  </Told>
</div>

<style>
.inputs:not(:has(*)) {
  display: none;
}

.edits-end {
  /* Over the edges of the keys below too. */
  margin-inline: -0.25rem;
  padding-inline: 0.25rem;
  position: sticky;
  bottom: 0;
  z-index: 1;
  display: grid;
  gap: 0.5rem;
  justify-items: start;
  padding-block: 0.75rem 1rem;
  background: var(--panel);
  border-top: 1px solid var(--seam);
}

.loses {
  display: flex;
  gap: 0.375rem;
}

.help {
  display: grid;
  gap: 0.375rem;
}
</style>
