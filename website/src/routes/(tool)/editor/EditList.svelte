<script lang="ts">
import { Button } from "@ui-sdk/svelte/button";
import { MediaQuery } from "svelte/reactivity";
import { desk } from "../desk/desk.svelte.ts";
import { type DeskFile, sizeOf } from "../desk/file.ts";
import { keeper } from "../desk/keep.svelte.ts";
import { lostOf } from "../desk/outline.ts";
import Icon from "../parts/Icon.svelte";
import { sizeText } from "../parts/papers.ts";
import SignatureNote from "../parts/SignatureNote.svelte";
import { sameSize } from "./geometry.ts";
import { fateOf, type Listed, type Mark, type Session } from "./session.svelte.ts";
import Told from "./Told.svelte";

// What is on the pages until it is applied, for the side of the editor or its sheet.
interface Props {
  addKey: (key: HTMLElement) => void;
  /** Why Apply cannot run now; null if it can. */
  blocked: string | null;
  hint: string;
  onAdd: () => void;
  onApply: () => void;
  onPoint: (mark: Mark) => void;
  onRepeat: (edit: Listed) => void;
  onReveal: (edit: Listed) => void;
  session: Session;
}

const LIST = new Intl.ListFormat("en");

const { addKey, blocked, hint, onAdd, onApply, onPoint, onRepeat, onReveal, session }: Props = $props();
let add: HTMLElement | undefined;
const coarse = new MediaQuery("pointer: coarse", false);
/** Why the edits cannot change. */
const busy = $derived(session.applying && desk.job ? `Busy: ${desk.job.label}` : null);
const redacts = $derived(
  session.mode === "redact" || session.marks.length > 0 || session.listed.some(({ kind }) => kind === "box"),
);
const crops = $derived(session.mode === "crop" || session.listed.some(({ kind }) => kind === "crop"));
/** Of a drag on the page and one of what is on it. */
const drags = $derived(
  {
    crop: [
      "Drag a side or corner, or draw a crop on the page. Drag the crop to move it.",
      "Hold Space to drag the page.",
    ],
    hand: ["Drag what is on the page to move it, or by a corner to resize it.", ""],
    redact: [
      "Drag to draw a box. Drag what is on the page to move it, or by a corner to resize it.",
      "Hold Space to drag the page.",
    ],
  }[session.mode],
);
const losing = $derived(
  session.due.map((file) => ({ file, lost: lostOf(file) })).filter(({ lost }) => lost.length > 0),
);
const unchosen = $derived(
  busy ?? (session.chosen ? null : session.mode === "crop" ? "Crop the page first" : "Select a box or image first"),
);
/** Why the crop of the page cannot go. */
const uncropped = $derived.by(() => {
  const { crop, ref, sheet } = session;
  if (!(ref && sheet)) {
    return "Measuring the pages";
  }
  return sameSize(sheet, crop?.box ?? sizeOf(ref)) ? "The whole page shows" : busy;
});

/** What there is to know of `edit`. */
function told(edit: Listed): string {
  const { box, file, image, kind } = edit;
  const parts = [
    image?.name,
    kind === "crop" && (session.isWhole(edit) ? "Whole page" : `${sizeText(box)}, hides the rest`),
    session.isHidden(edit) && `Outside the crop: ${kind === "box" ? "still removed" : "hidden, not removed"}`,
    file !== session.file && file.name,
  ];
  return parts.filter((part) => typeof part === "string").join(" · ");
}

/** Names `file` if it is not the one shown. */
function other(file: DeskFile, before: string): string {
  return file === session.file ? "" : `${before}${file.name}`;
}

/** Removes an edit and focuses the last key of the entry beside it. */
function remove(id: string, key: HTMLElement): void {
  const entry = key.closest("li");
  const beside = entry?.nextElementSibling ?? entry?.previousElementSibling;
  const next =
    [...(beside?.querySelectorAll("button") ?? [])].at(-1) ??
    (add?.isConnected ? add : document.querySelector<HTMLElement>(".board-page"));
  next?.focus();
  session.remove(id);
}
</script>

{#if session.listed.length + session.marks.length > 0}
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
  {#if session.mode === "redact"}
    <Told
      attach={(key) => {
        add = key;
        addKey(key);
      }}
      blocked={busy}
      icon="add"
      onclick={onAdd}
    >
      Add box
    </Told>
  {:else if session.mode === "crop"}
    <Told blocked={uncropped} icon="fit-page" onclick={() => session.showWhole()}>Show whole page</Told>
  {/if}
  {#if session.edits.length > 0}
    {#if session.mode !== "crop"}
      <Told blocked={unchosen} icon="duplicate" onclick={() => session.chosen && session.duplicate(session.chosen)}>
        Duplicate
      </Told>
    {/if}
    <Told
      blocked={unchosen ??
        (session.file?.pages.length === 1 ? "The file has no other page" : null) ??
        (session.unmeasured.length > 0 ? "Measuring the pages" : null)}
      icon="spread"
      onclick={() => session.chosen && onRepeat(session.chosen)}
    >
      Repeat on pages…
    </Told>
  {/if}
  <Told
    blocked={busy ?? (session.edits.length === 0 ? "Nothing to clear" : null)}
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
      Keyboard: arrows move what is selected, Shift and arrows resize it, Delete removes it.{session.mode === "crop"
        ? " Tab goes to its sides, which arrows move alone."
        : ""}
      + and − zoom, 0 is 100%.
    </p>
  {/if}
</div>
{#if crops}
  <p class="hint">A crop hides what is outside it, but leaves it in the file. Redact removes it.</p>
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
  <SignatureNote files={session.due} />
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
/* Many scroll with what is around them, under Apply. */
.edits {
  display: grid;
  gap: 0.375rem;
  list-style: none;
}

li {
  display: flex;
  gap: 0.375rem;
  align-items: center;
}

.edits-end {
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
