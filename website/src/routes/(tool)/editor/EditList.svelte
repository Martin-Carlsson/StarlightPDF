<script lang="ts">
import { Button } from "@ui-sdk/svelte/button";
import { MediaQuery } from "svelte/reactivity";
import { desk } from "../desk/desk.svelte.ts";
import type { DeskFile } from "../desk/file.ts";
import { keeper } from "../desk/keep.svelte.ts";
import Icon from "../parts/Icon.svelte";
import { fateOf, type Listed, lostOf, type Mark, type Session } from "./session.svelte.ts";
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
  session.mode === "redact" || session.marks.length > 0 || session.listed.some(({ image }) => image === null),
);
const losing = $derived(
  session.due.map((file) => ({ file, lost: lostOf(file) })).filter(({ lost }) => lost.length > 0),
);
const unchosen = $derived(busy ?? (session.chosen ? null : "Select a box or image first"));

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
          {#if edit.image || edit.file !== session.file}
            <span class="hint">{edit.image?.name}{other(edit.file, edit.image ? " · " : "")}</span>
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
  {/if}
  {#if session.edits.length > 0}
    <Told blocked={unchosen} icon="duplicate" onclick={() => session.chosen && session.duplicate(session.chosen)}>
      Duplicate
    </Told>
    <Told
      blocked={unchosen ?? (session.file?.pages.length === 1 ? "The file has no other page" : null)}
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
    <p>
      {session.mode === "redact" ? "Drag to draw a box." : "Drag to move the page."} Drag what is on it to move it, or
      by a corner to resize it. Two fingers move and zoom the page.
    </p>
  {:else}
    <p>
      Mouse: {session.mode === "redact" ? "drag to draw a box. Drag" : "drag"} what is on the page to move it, or by a
      corner to resize it. {session.mode === "redact" ? "Hold Space to drag the page." : ""}
    </p>
    <p>
      Keyboard: arrows move what is selected, Shift and arrows resize it, Delete removes it. + and − zoom, 0 is 100%.
    </p>
  {/if}
</div>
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
