<script lang="ts">
import { Button } from "@ui-sdk/svelte/button";
import { Progress, ProgressIndicator, ProgressTrack } from "@ui-sdk/svelte/progress";
import type { Snippet } from "svelte";
import { startHere } from "../console/panels.ts";
import { desk } from "../desk/desk.svelte.ts";
import type { DeskFile } from "../desk/file.ts";
import type { Job } from "../job.svelte.ts";
import SignatureNote from "../parts/SignatureNote.svelte";
import type { Failure } from "./in-file.ts";
import type { Run } from "./run.svelte.ts";

// A tool's panel: its fields, the key that applies them, and under it the job, then what came of it.
interface Props {
  /** What its key says. */
  action: string;
  /** Why it cannot apply now; null if it can. */
  blocked: string | null;
  /** The files it would change. */
  changes?: readonly DeskFile[];
  children: Snippet;
  /** The job to show, if not that of the desk. */
  job?: Job | null;
  onApply: () => Promise<void> | void;
  run?: Run;
  /** What it would do, which stays in view with its key. */
  summary?: Snippet;
}

const LISTED = 3;
/** In pixels: what the fields need to be used above what stays in view. */
const ROOM = 160;
/** Enter in them does nothing of its own that a user would expect. */
const PLAIN = "[role=radio], [role=switch], [role=checkbox], input[type=range]";

const { action, blocked, changes = [], children, job: own = null, onApply, run, summary }: Props = $props();
const id = $props.id();
const job = $derived(own ?? desk.job);
const told = $derived(job === null ? (run?.told ?? null) : null);
/** What was made, but for what the key already says. */
const done = $derived(told?.done?.filter((line) => line !== blocked) ?? []);
const failed: readonly Failure[] = $derived(told?.failed ?? []);
let form: HTMLFormElement | undefined;

/** Whether the Cancel key has the focus. */
let onCancel = false;

$effect(() => {
  if (job === null) {
    if (onCancel) {
      onCancel = false;
      form?.querySelector<HTMLElement>("[type=submit]")?.focus();
    }
    return;
  }
  function hear({ target }: FocusEvent): void {
    // Once the job is over the key is gone, and the focus is elsewhere.
    if (job !== null) {
      onCancel = target instanceof Element && target.matches(".panel-cancel");
    }
  }
  document.addEventListener("focusin", hear);
  return () => document.removeEventListener("focusin", hear);
});

async function submit(event: SubmitEvent): Promise<void> {
  event.preventDefault();
  if (blocked === null && job === null) {
    await onApply();
  }
}

/** Enter applies from every field. */
function applyOnEnter(root: HTMLFormElement): () => void {
  function hear(event: KeyboardEvent): void {
    if (event.key === "Enter" && !event.repeat && event.target instanceof Element && event.target.matches(PLAIN)) {
      event.preventDefault();
      event.stopPropagation();
      root.requestSubmit();
    }
  }
  form = root;
  root.addEventListener("keydown", hear, true);
  return () => root.removeEventListener("keydown", hear, true);
}

/** Keeps `end` in view if that leaves the fields room, and never over the one that has the focus. */
function pin(end: HTMLElement): () => void {
  const view = end.closest("[role=dialog]");
  const observer = new ResizeObserver(() => {
    const height = end.offsetHeight;
    const pinned = view !== null && view.clientHeight - height >= ROOM;
    end.classList.toggle("pinned", pinned);
    form?.style.setProperty("--covered", `${pinned ? height : 0}px`);
    const focused = form?.querySelector(".fields :focus");
    if (focused) {
      show(focused);
    }
  });
  observer.observe(end);
  if (view) {
    observer.observe(view);
  }
  return () => observer.disconnect();
}

function show(element: Element): void {
  element.scrollIntoView({ behavior: "instant", block: "nearest" });
}
</script>

<form class="stack" onsubmit={submit} {@attach applyOnEnter} {@attach startHere}>
  <div class="stack fields">
    {@render children()}
  </div>
  <div class="stack end" {@attach pin}>
    {@render summary?.()}
    <SignatureNote files={changes} />
    <div class="keys">
      <Button
        type="submit"
        data-variant="solid"
        disabled={blocked !== null || job !== null}
        focusableWhenDisabled
        aria-describedby={`${id}-why`}
        >{action}</Button
      >
      {#if job}
        <Button class="panel-cancel" aria-label={`Cancel ${job.label.toLowerCase()}`} onclick={() => job.cancel()}>
          Cancel
        </Button>
      {/if}
    </div>
    {#if job}
      <div class="job" {@attach show}>
        <p id={`${id}-why`}>
          {job.label}{job.part && job.part.total > 1 ? ` ${job.part.done} of ${job.part.total}` : ""}
        </p>
        <Progress aria-label={job.label} max={1} value={job.progress}>
          <ProgressTrack><ProgressIndicator /></ProgressTrack>
        </Progress>
      </div>
    {:else if blocked !== null}
      <p class="hint" id={`${id}-why`}>{blocked}</p>
    {/if}
    <output class="outcome">
      {#if done.length > 0}
        <div class="panel-told" {@attach show}>
          {#each done as line (line)}
            <p>{line}</p>
          {/each}
        </div>
      {/if}
      {#if told?.left || failed.length > 0}
        <div class="panel-missed" {@attach show}>
          {#if told?.left}
            <p>{told.left}</p>
          {/if}
          {#each failed.slice(0, LISTED) as { name, why }, index (index)}
            <p>{name}: {why}</p>
          {/each}
          {#if failed.length > LISTED}
            <p>{failed.length - LISTED} more failed.</p>
          {/if}
        </div>
      {/if}
    </output>
  </div>
</form>

<style>
/* Four of them fit a small phone. */
form :global([data-slot="segmented-control-item"]) {
  flex: auto;
  padding-inline: 0;
}

/* Over the padding of the panel, below which the fields scroll. */
.end {
  padding: 0.75rem 1rem 1rem;
  margin: 0 -1rem -1rem;
  background: var(--panel);
  border-top: 1px solid var(--seam);

  &:global(.pinned) {
    position: sticky;
    bottom: -1rem;
    z-index: 1;
  }
}

/* What gets the focus is not behind it. */
.fields :global(*) {
  scroll-margin-block-end: calc(var(--covered, 0px) + 0.5rem);
}

.keys {
  display: flex;
  gap: 0.75rem;
}

.job,
.outcome,
.panel-told,
.panel-missed {
  display: grid;
  gap: 0.375rem;
  overflow-wrap: anywhere;
}

.outcome:not(:has(p)) {
  display: none;
}
</style>
