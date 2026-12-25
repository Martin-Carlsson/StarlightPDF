<script lang="ts">
import { Button } from "@ui-sdk/svelte/button";
import {
  Command,
  CommandGroup,
  CommandGroupLabel,
  CommandInput,
  CommandItem,
  CommandList,
  CommandStatus,
} from "@ui-sdk/svelte/command";
import { Progress, ProgressIndicator, ProgressTrack } from "@ui-sdk/svelte/progress";
import { onMount } from "svelte";
import { startHere } from "../../console/panels.ts";
import { pagesText } from "../../console/target.ts";
import { desk } from "../../desk/desk.svelte.ts";
import type { DeskFile } from "../../desk/file.ts";
import { counted } from "../../desk/names.ts";
import { openEditor } from "../../editor/open.ts";
import { plainly } from "../../library.ts";
import Tip from "../../parts/Tip.svelte";
import { namesOf } from "../../parts/text.ts";
import type { PanelProps } from "../../tools.ts";
import { type Found, finder } from "./finder.svelte.ts";
import RedactMatches from "./RedactMatches.svelte";
import { boxesAt } from "./redact.ts";
import { copyText, saveText } from "./save-text.ts";
import { type Match, snippetOf } from "./text.ts";

/** How many results show at first, and how many more each time the last is reached. */
const SHOWN = 50;
/** How many of the pages that cannot be read are named. */
const NAMED = 3;
/** How many runs of pages of a file are. */
const ROWS = 5;
const LIST = new Intl.ListFormat("en");

/** `pages`, which go up, as text with those in a row as one. */
function numbered(pages: readonly number[]): string {
  const rows: [first: number, last: number][] = [];
  for (const page of pages) {
    const row = rows.at(-1);
    if (row && row[1] === page - 1 && pages.length > 2) {
      row[1] = page;
    } else {
      rows.push([page, page]);
    }
  }
  const texts = rows.map(([first, last]) => (first === last ? `${first}` : `${first}–${last}`));
  const listed = texts.length > ROWS ? [...texts.slice(0, ROWS), `${texts.length - ROWS} more`] : texts;
  return `${pages.length === 1 ? "page" : "pages"} ${LIST.format(listed)}`;
}

const { close: _ }: PanelProps = $props();
let shown = $state(SHOWN);

/** The results that show, by file. */
const results = $derived.by(() => {
  const list: { readonly file: DeskFile; readonly items: { readonly found: Found; readonly match: Match }[] }[] = [];
  let left = shown;
  for (const found of finder.found) {
    const items = found.matches.slice(0, left).map((match) => ({ found, match }));
    left -= items.length;
    if (items.length === 0) {
      break;
    }
    const last = list.at(-1);
    if (last?.file === found.file) {
      last.items.push(...items);
    } else {
      list.push({ file: found.file, items });
    }
  }
  return list;
});
const reading = $derived(!finder.stopped && finder.unread.length > 0);
const summary = $derived.by(() => {
  if (finder.wanted === "") {
    return "Finds text in capitals or not, also over line breaks.";
  }
  if (finder.count === 0) {
    return reading ? "Reading text" : "No matches";
  }
  const matches = counted(finder.count, "match", "matches");
  const where = `${counted(finder.found.length, "page")} in ${counted(finder.files.length, "file")}`;
  return `${matches} on ${where}${reading ? " so far" : ""}`;
});
/** The files and pages that are not searched, and why. */
const skipped = $derived([
  ...desk.files.flatMap((file) => {
    const why = desk.refusal(file);
    return why === null ? [] : [`${file.name}: ${why}.`];
  }),
  ...finder.unreadable.slice(0, NAMED).map(({ file, index, why }) => `${file.name}, page ${index + 1}: ${why}`),
  ...(finder.unreadable.length > NAMED
    ? [`${counted(finder.unreadable.length - NAMED, "more page")} could not be read.`]
    : []),
  ...(finder.stopped && finder.unread.length > 0 ? [`${counted(finder.unread.length, "page")} not read yet.`] : []),
]);
/** The pages of which some text is missing, by file, and why. */
const dark = $derived.by(() => {
  const { gaps } = finder;
  if (gaps.length === 0) {
    return null;
  }
  const files = [...Map.groupBy(gaps, ({ file }) => file)].map(
    ([{ name }, its]) => `${name}, ${numbered(its.map(({ index }) => index + 1))}`,
  );
  const more = files.length > NAMED ? `; ${counted(files.length - NAMED, "more file")}` : "";
  const why = [...new Set(gaps.map((gap) => gap.why))].slice(0, NAMED).join("; ");
  return `Text on ${counted(gaps.length, "page")} cannot be read, so it was not searched: ${files.slice(0, NAMED).join("; ")}${more} (${why}).`;
});
const textless = $derived(
  finder.textless.length === 0
    ? null
    : `${counted(finder.textless.length, "page")} without text in ${namesOf([...new Set(finder.textless.map(({ file }) => file))])}.`,
);
/** Why nothing can be done with the matches; null if it can. */
const without = $derived(finder.count === 0 ? "No matches" : null);

onMount(() => {
  finder.stopped = false;
  return () => finder.leave();
});

$effect(() => {
  if (finder.wanted !== "" && reading && desk.job === null) {
    finder.read();
  }
});

// The strips show what the list does.
$effect(() => {
  desk.found = new Map(finder.found.map(({ page, matches }) => [page.id, matches.length]));
  return () => {
    desk.found = new Map();
  };
});

/** Opens the editor at the result `value`. */
async function show(value: string): Promise<void> {
  const [id, place] = value.split(" ");
  const found = finder.found.find(({ page }) => page.id === id);
  const match = found?.matches.find((one) => String(one.start) === place);
  if (found && match) {
    try {
      const boxes = await boxesAt(found, match);
      await openEditor("hand", found.page.id, boxes);
    } catch (error) {
      desk.refuse(`Cannot show page ${found.index + 1} of ${found.file.name}`, plainly(error));
    }
  }
}
</script>

<div class="stack" {@attach startHere}>
  <Command
    class="find"
    filter={false}
    status={reading && finder.wanted !== "" ? "loading" : "idle"}
    bind:query={finder.query}
    onAction={show}
    onQueryChange={() => {
      shown = SHOWN;
    }}
    onLoadMore={() => {
      shown += SHOWN;
    }}
  >
    <CommandInput aria-label="Find in all files" placeholder="Find text" />
    <CommandStatus>{summary}</CommandStatus>
    <CommandList>
      {#each results as { file, items } (file.id)}
        <CommandGroup>
          <CommandGroupLabel>{file.name}</CommandGroupLabel>
          {#each items as { found, match } (`${found.page.id} ${match.start}`)}
            {const snippet = $derived(snippetOf(found.text, match))}
            <CommandItem
              value={`${found.page.id} ${match.start}`}
              label={`Page ${found.index + 1}: ${snippet.before}${snippet.found}${snippet.after}`}
            >
              <span class="find-text">{snippet.before}<mark>{snippet.found}</mark>{snippet.after}</span>
              <span class="find-page">Page {found.index + 1}</span>
            </CommandItem>
          {/each}
        </CommandGroup>
      {/each}
    </CommandList>
  </Command>
  {#if desk.job}
    <div class="find-job">
      <Progress aria-label={desk.job.label} max={1} value={desk.job.progress}>
        <ProgressTrack><ProgressIndicator /></ProgressTrack>
      </Progress>
      <Button aria-label={`Cancel ${desk.job.label.toLowerCase()}`} onclick={() => desk.job?.cancel()}>Cancel</Button>
    </div>
  {/if}
  {#if finder.wanted !== ""}
    <div class="find-keys">
      <Tip
        label="Select pages with matches"
        plain
        why={without}
        onclick={() => desk.select(finder.found.map(({ page }) => page.id))}
      >
        Select pages with matches
      </Tip>
      <RedactMatches blocked={reading ? "Text is being read" : (without ?? desk.busy)} missed={skipped.length > 0} />
    </div>
  {/if}
  {#if finder.wanted !== "" && !reading}
    {#each skipped as line (line)}
      <p class="hint">{line}</p>
    {/each}
    {#if dark !== null}
      <p class="hint">{dark}</p>
    {/if}
    {#if textless !== null}
      <p class="hint">{textless}</p>
    {/if}
    {#if finder.stopped && finder.unread.length > 0}
      <Button onclick={() => finder.read()}>Read the rest</Button>
    {/if}
  {/if}
  <p class="hint">
    Not found: text split by a hyphen at a line end, over two pages, or in images, as in scans.{finder.mixed
      ? " Lines that mix right-to-left text with numbers or other letters may be missed."
      : ""}
  </p>
  <section class="find-out">
    <h3>Text of {pagesText()}</h3>
    <div class="find-keys">
      <Tip label="Save text" plain why={desk.busy} onclick={saveText}>Save text</Tip>
      <Tip label="Copy text" plain why={desk.busy} onclick={copyText}>Copy text</Tip>
    </div>
  </section>
</div>

<style>
.find-text {
  overflow-wrap: anywhere;
}

.find-page {
  color: var(--ui-muted-foreground);
  font-size: 0.75rem;
  white-space: nowrap;
}

mark {
  border-radius: 0.125rem;
  background: var(--match);
  color: inherit;
}

.find-job,
.find-keys {
  display: flex;
  flex-wrap: wrap;
  gap: 0.5rem;
  align-items: center;
}

.find-job > :global(:first-child) {
  flex: 1;
}

.find-out {
  display: grid;
  gap: 0.5rem;
  padding-top: 0.75rem;
  border-top: 1px solid var(--seam);
  overflow-wrap: anywhere;
}

h3 {
  font-size: 0.8125rem;
  font-weight: 600;
}
</style>
