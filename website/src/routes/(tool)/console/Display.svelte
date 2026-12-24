<script lang="ts">
import { announce } from "@ui-sdk/core";
import { Button } from "@ui-sdk/svelte/button";
import { Progress, ProgressIndicator, ProgressTrack } from "@ui-sdk/svelte/progress";
import { tick, untrack } from "svelte";
import { version } from "../app/version.svelte.ts";
import { desk } from "../desk/desk.svelte.ts";
import { focusPage } from "../desk/focus.ts";
import type { Job } from "../job.svelte.ts";
import Tip from "../parts/Tip.svelte";
import { partsOf } from "./parts-of.ts";
import { ready } from "./ready.svelte.ts";
import { targetText } from "./target.ts";

// Says what the keys act on, and what is done and under way; screen readers hear less of a job than it shows.

/** In milliseconds: how long something shows that something else would hide. */
const MOMENT = 2000;
/** Of a job, of how many parts each is heard. */
const PARTS = 4;

/** How many letters at the end of a name always show: its extension, and what tells it from others. */
const TAIL = 8;
/** How many letters a name has at most to be always whole. */
const SHORT = 11;

/** What was done while a job runs, for a moment. */
let aside: string | null = $state(null);
/** What came of a job, for a moment. */
let held: string | null = $state(null);
let holding: ReturnType<typeof setTimeout> | undefined;
let last: Job | null = null;

/** What the keys act on; while a job runs, what it does. */
const target = $derived.by(() => {
  if (ready.state === "failed") {
    return "Not loaded";
  }
  if (ready.state === "loading" && desk.files.length + desk.opening.length === 0) {
    return "Loading";
  }
  return desk.job ? (desk.job.about ?? untrack(targetText)) : targetText();
});

/** What is happening, or happened last. */
const text = $derived.by(() => {
  const { chosen, files, job, note } = desk;
  if (held !== null) {
    return held;
  }
  if (job) {
    const { label, part } = job;
    return aside ?? (part && part.total > 1 ? `${label} ${part.done}/${part.total}` : label);
  }
  if (ready.state === "failed") {
    return "Check your connection";
  }
  if (note === "" && ready.state === "loading") {
    return "Getting the PDF tools and your files";
  }
  if (note === "" && version.waits) {
    return "New version ready";
  }
  if (note === "" && files.length > 0 && chosen.length === 0) {
    return "Nothing selected: acting on all";
  }
  return note || "Ready";
});

/** How many of `PARTS` the job has done. */
const parts = $derived(Math.floor((desk.job?.progress ?? 0) * PARTS));

$effect(() => {
  if (desk.job) {
    announce(untrack(() => `${desk.job?.label}: ${target}`));
  }
});
$effect(() => {
  if (parts > 0 && parts < PARTS) {
    announce(`${untrack(() => desk.job?.label)}, ${(100 * parts) / PARTS}%`);
  }
});

// Each note is heard, also one that is as the last; with none, what is selected now.
$effect(() => {
  if (desk.notes === 0) {
    return;
  }
  const note = untrack(() => desk.note);
  if (note === "") {
    if (untrack(() => desk.job === null && desk.files.length > 0)) {
      announce(untrack(() => (desk.selected.length === 0 ? "Nothing selected" : target)));
    }
    return;
  }
  announce(note);
  aside = note;
  const timer = setTimeout(() => {
    aside = null;
  }, MOMENT);
  return () => {
    clearTimeout(timer);
    aside = null;
  };
});

// Files that open once a job ends would hide what came of it.
$effect(() => {
  clearTimeout(holding);
  if (desk.job) {
    last = desk.job;
    held = null;
  } else if (last) {
    // If nothing did, the note is of the files.
    const { came } = last;
    last = null;
    held = untrack(() => (came && desk.opening.length > 0 ? desk.note : null));
    holding = setTimeout(() => {
      held = null;
    }, MOMENT);
  }
});

const phase = $derived(desk.job ? "busy" : desk.opening.length > 0 ? "opening" : "ready");
/** Whether the focus goes back to the pages once the job has ended. */
let returns = false;

/** Whether `event` is of the keyboard, whose focus was on a key that goes. */
function typed(event: MouseEvent): boolean {
  return event.detail === 0;
}

async function back(): Promise<void> {
  await tick();
  if (desk.at !== null) {
    focusPage(desk.at);
  }
}

$effect(() => {
  if (!desk.job && returns) {
    returns = false;
    back();
  }
});
</script>

{#snippet line(text: string)}
  {#each partsOf(text) as { name, text: part }, index (index)}
    {#if name && part.length <= SHORT}
      <span class="display-name">{part}</span>
    {:else if name}
      <span class="display-name"><span class="line-start">{part.slice(0, -TAIL)}</span>{part.slice(-TAIL)}</span>
    {:else}
      <span class="display-words">{part}</span>
    {/if}
  {/each}
{/snippet}

<div class="display" data-state={phase}>
  <div class="display-text">
    <span class="display-target" title={target}>{@render line(target)}</span>
    <span class="display-status" title={text}>{@render line(text)}</span>
  </div>
  {#if desk.job}
    <Progress class="display-progress" aria-label={desk.job.label} max={1} value={desk.job.progress}>
      <ProgressTrack><ProgressIndicator /></ProgressTrack>
    </Progress>
    <Button
      class="display-cancel"
      onclick={(event: MouseEvent) => {
        returns = typed(event);
        desk.job?.cancel();
      }}
    >
      Cancel
    </Button>
  {:else if desk.opening.length > 0 && !desk.asking}
    <Button class="display-cancel" onclick={() => desk.cancelOpening()}>Cancel</Button>
  {:else if desk.chosen.length > 0}
    <Button
      class="display-clear"
      aria-label="Clear selection"
      onclick={(event: MouseEvent) => {
        desk.select([]);
        if (typed(event)) {
          back();
        }
      }}
    >
      Clear
    </Button>
  {:else if version.waits}
    <Tip class="display-reload" label="Reload for the new version" onclick={async () => version.reload()}>Reload</Tip>
  {/if}
</div>
