<script lang="ts">
import { Button } from "@ui-sdk/svelte/button";
import { onMount, tick } from "svelte";
import { desk } from "../../desk/desk.svelte.ts";
import type { DeskFile, PageRef } from "../../desk/file.ts";
import { counted } from "../../desk/names.ts";
import { turnedBox } from "../../editor/geometry.ts";
import { openEditor } from "../../editor/open.ts";
import LossNote from "../../parts/LossNote.svelte";
import { namesOf, noted } from "../../parts/text.ts";
import type { PanelProps } from "../../tools.ts";
import PanelForm from "../PanelForm.svelte";
import { type Comment, comments, commentsOn, remove } from "./comments.svelte.ts";
import { run } from "./settings.svelte.ts";

interface Entry {
  readonly comment: Comment;
  readonly file: DeskFile;
  /** Of its page in `file`, from 1. */
  readonly number: number;
  readonly page: PageRef;
}

/** More would be slow to show. */
const LISTED = 100;

const { close }: PanelProps = $props();
let list: HTMLElement | undefined = $state();
/** Whether all were read once: until then nothing is there to take the focus. */
let ready = $state(false);

const wanted = $derived(new Set(desk.targetPages));
const sources = $derived([
  ...new Set(desk.targetPages.flatMap(({ source }) => (source.kind === "pdf" ? [source] : []))),
]);
const unread = $derived(sources.filter((source) => !(comments.of(source) || comments.failed.has(source))));
const failed = $derived(
  sources.flatMap((source) => {
    const why = comments.failed.get(source);
    const { name = source.name } = desk.targets.find(({ pages }) => pages.some((page) => page.source === source)) ?? {};
    return why === undefined ? [] : [{ name, why }];
  }),
);
const entries: readonly Entry[] = $derived(
  desk.targets.flatMap((file) =>
    file.pages.flatMap((page, index) =>
      wanted.has(page) ? commentsOn(page).map((comment) => ({ comment, file, number: index + 1, page })) : [],
    ),
  ),
);
const files = $derived([...new Set(entries.map(({ file }) => file))]);
const unreadable = $derived(entries.filter(({ comment }) => comment.text === null).length);
const blocked = $derived.by(() => {
  if (entries.length > 0 && unread.length === 0) {
    return null;
  }
  if (unread.length > 0) {
    return "Looking for comments";
  }
  if (failed.length > 0) {
    return "No comments could be read";
  }
  return run.told?.done?.join(" ") ?? "No comments";
});

onMount(() => comments.reset());

$effect(() => {
  for (const source of unread) {
    comments.read(source).catch(reportError);
  }
  ready ||= unread.length === 0;
});

function nameOf({ comment, number }: Entry): string {
  return `${comment.kind.toLowerCase()} on page ${number}`;
}

async function take(gone: readonly Entry[]): Promise<void> {
  const byPage = new Map(
    [...Map.groupBy(gone, ({ page }) => page)].map(([page, found]) => [page, found.map(({ comment }) => comment)]),
  );
  const targets = [...new Set(gone.map(({ file }) => file))];
  await run.start(
    "Removing comments",
    async (job) => remove(job, targets, byPage),
    ({ failed: refused, made, removed }) => {
      if (made.size === 0) {
        return { failed: refused };
      }
      const count = [...removed.values()].reduce((sum, one) => sum + one.count, 0);
      const kept = [...removed.values()].reduce((sum, one) => sum + one.kept, 0);
      const traced = [...removed].filter(([, one]) => one.traced).map(([file]) => file);
      const note = noted(`Removed ${counted(count, "comment")}`, [...made.keys()]);
      desk.swap(new Map([...made].map(([file, one]) => [file, [one]])), note);
      return {
        done: [
          `${note}.`,
          ...(kept > 0 ? [`${counted(kept, "comment")} could not be removed.`] : []),
          ...(traced.length > 0
            ? [`Replies to what was removed, or its text, may still be in ${namesOf(traced)}.`]
            : []),
        ],
        failed: refused,
      };
    },
  );
}

/** Opens the editor at the comment. */
async function show({ comment: { at, box }, page }: Entry): Promise<void> {
  const size = page.source.sizes[page.index];
  await openEditor("hand", page.id, box && size ? [turnedBox(box, size, page.turns)] : [], at);
}

/** Removes `entry`, the one at `index`; the focus goes to what takes its place, or to what is left. */
async function takeOne(entry: Entry, index: number): Promise<void> {
  const form = list?.closest("form");
  await take([entry]);
  await tick();
  if (document.activeElement === null || document.activeElement === document.body) {
    const keys = [...(list?.querySelectorAll<HTMLElement>(".remove") ?? [])];
    (keys[Math.min(index, keys.length - 1)] ?? form?.querySelector<HTMLElement>("[type=submit]"))?.focus();
  }
}
</script>

{#if ready}
  <PanelForm action="Remove all" {blocked} changes={files} onApply={async () => take(entries)} {run}>
    {#if entries.length > 0}
      <ul bind:this={list}>
        {#each entries.slice(0, LISTED) as entry, index (index)}
          <li>
            {#if desk.targets.length > 1 && entries[index - 1]?.file !== entry.file}
              <h3>{entry.file.name}</h3>
            {/if}
            <p class="hint">
              {entry.comment.kind}, page {entry.number}{entry.comment.author && `, ${entry.comment.author}`}
            </p>
            {#if entry.comment.text === null}
              <p>It cannot be read.</p>
            {:else if entry.comment.text}
              <p class="text">{entry.comment.text}</p>
            {/if}
            {#if entry.comment.attached > 0}
              <p class="hint">Removing it also removes {counted(entry.comment.attached, "reply", "replies")}.</p>
            {/if}
            {#if !entry.comment.attachedAll}
              <p class="hint">Removing it may leave replies to it in the file.</p>
            {/if}
            <div class="keys">
              <Button
                aria-label={`Show ${nameOf(entry)}`}
                onclick={async () => {
                  close();
                  await show(entry);
                }}
                >Show</Button
              >
              <Button
                class="remove"
                aria-label={`Remove ${nameOf(entry)}`}
                disabled={desk.job !== null}
                focusableWhenDisabled
                onclick={async () => takeOne(entry, index)}
                >Remove</Button
              >
            </div>
          </li>
        {/each}
      </ul>
    {/if}
    {#if entries.length > LISTED}
      <p>{entries.length - LISTED} more, not listed.</p>
    {/if}
    {#each failed as { name, why }, index (index)}
      <p>Could not look for comments in {name}: {why}</p>
    {/each}
    {#snippet summary()}
      {#if entries.length > 0}
        <p>{counted(entries.length, "comment")} on {counted(new Set(entries.map(({ page }) => page)).size, "page")}</p>
        {#if unreadable > 0}
          <p>{unreadable} of them cannot be read.</p>
        {/if}
      {/if}
      <LossNote {files} />
    {/snippet}
  </PanelForm>
{:else}
  <p class="empty">Looking for comments</p>
{/if}

<style>
ul {
  display: grid;
  gap: 1rem;
}

li {
  display: grid;
  gap: 0.25rem;
  overflow-wrap: anywhere;
}

h3 {
  font-weight: 600;
}

.text {
  white-space: pre-wrap;
}

.keys {
  display: flex;
  gap: 0.75rem;
}
</style>
