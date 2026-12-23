<script lang="ts">
import { confirm } from "@ui-sdk/svelte/alert-dialog";
import { Button } from "@ui-sdk/svelte/button";
import { OverlayHost } from "@ui-sdk/svelte/overlays";
import { tick } from "svelte";
import { type Entry, merge, openPages } from "./arrange.ts";
import Version from "./Version.svelte";

const TURNS = ["", "rotate-90", "rotate-180", "rotate-270"];

let input: HTMLInputElement;
let entries: readonly Entry[] = $state.raw([]);
let failed: readonly string[] = $state.raw([]);
let unmerged = $state(false);
let opening = Promise.resolve();

async function add(file: File): Promise<void> {
  try {
    const opened = await openPages(file);
    entries = [...entries, ...opened];
  } catch {
    failed = [...failed, file.name];
  }
}

// One file at a time, so the pages keep the files' order.
function open(files: Iterable<File>): void {
  failed = [];
  for (const file of files) {
    opening = opening.then(() => add(file));
  }
}

async function move(entry: Entry, by: number, button: HTMLElement): Promise<void> {
  const to = entries.indexOf(entry) + by;
  entries = entries.filter((other) => other !== entry).toSpliced(to, 0, entry);
  await tick();
  // Moving the element in the document may have blurred it.
  button.focus();
}

function turn(entry: Entry): void {
  entries = entries.with(entries.indexOf(entry), { ...entry, turns: (entry.turns + 1) % TURNS.length });
}

function remove(entry: Entry, button: HTMLElement): void {
  const item = button.closest("li");
  const next = item?.nextElementSibling ?? item?.previousElementSibling;
  // The next page's Delete, or Open PDFs after the last page.
  const target =
    next?.querySelector<HTMLElement>("button:last-of-type") ?? document.querySelector<HTMLElement>("main button");
  target?.focus();
  entries = entries.filter((other) => other !== entry);
  URL.revokeObjectURL(entry.thumbnail);
}

async function download(): Promise<void> {
  unmerged = false;
  const kept = entries;
  let pdf: Blob | null = null;
  try {
    pdf = await merge(kept, false);
    if (pdf === null && (await confirm({ confirmLabel: "Download anyway", title: "Some content will be left out." }))) {
      pdf = await merge(kept, true);
    }
  } catch {
    unmerged = true;
  }
  if (pdf === null) {
    return;
  }
  const link = document.createElement("a");
  link.href = URL.createObjectURL(pdf);
  link.download = "arranged.pdf";
  link.click();
  URL.revokeObjectURL(link.href);
}
</script>

<svelte:head>
  <title>StarlightPDF</title>
  <meta name="description" content="StarlightPDF, an open-source PDF library, running in your browser.">
</svelte:head>

<svelte:window
  ondragover={(event) => event.preventDefault()}
  ondrop={(event) => {
    event.preventDefault();
    open(event.dataTransfer?.files ?? []);
  }}
/>

{#snippet action(label: string, path: string, onclick: (button: HTMLElement) => unknown, disabled = false)}
  <Button
    aria-label={label}
    {disabled}
    focusableWhenDisabled
    onclick={(event) => onclick(event.currentTarget as HTMLElement)}
  >
    <svg class="size-4 fill-none stroke-current" viewBox="0 0 16 16" aria-hidden="true"><path d={path} /></svg>
  </Button>
{/snippet}

<main class="flex flex-col gap-4 p-4">
  <div class="flex items-center gap-2">
    <Button onclick={() => input.click()}>Open PDFs</Button>
    or drop them here
    <Button class="ms-auto" data-variant="solid" disabled={entries.length === 0} onclick={download}>Download</Button>
  </div>
  <input
    bind:this={input}
    hidden
    type="file"
    accept=".pdf"
    multiple
    onchange={() => {
      open([...(input.files ?? [])]);
      // So that choosing the same file again is a change.
      input.value = "";
    }}
  >
  {#if failed.length > 0}
    <p role="alert">Cannot open {failed.join(", ")}</p>
  {/if}
  {#if unmerged}
    <p role="alert">Cannot merge these pages</p>
  {/if}
  <ol class="flex flex-wrap gap-4">
    {#each entries as entry, index (entry.thumbnail)}
      <li class="flex flex-col items-center gap-2">
        <img
          class={["size-40 border object-contain", TURNS[entry.turns]]}
          src={entry.thumbnail}
          alt={entry.name}
          draggable="false"
        >
        <div class="flex gap-1">
          {@render action(
            `Move ${entry.name} earlier`,
            "M13 8H3m4-4L3 8l4 4",
            (button) => move(entry, -1, button),
            index === 0,
          )}
          {@render action(
            `Move ${entry.name} later`,
            "M3 8h10M9 4l4 4-4 4",
            (button) => move(entry, 1, button),
            index === entries.length - 1,
          )}
          {@render action(`Turn ${entry.name} clockwise`, "M13 3v3.5H9.5M12.5 6.5A5 5 0 1 0 13 9", () => turn(entry))}
          {@render action(`Delete ${entry.name}`, "M4 4l8 8M12 4l-8 8", (button) => remove(entry, button))}
        </div>
      </li>
    {/each}
  </ol>
  <footer>
    <svelte:boundary>
      <Version />
      {#snippet pending()}
        Loading
      {/snippet}
    </svelte:boundary>
  </footer>
</main>
<OverlayHost />
