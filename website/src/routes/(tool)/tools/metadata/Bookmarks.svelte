<script lang="ts">
import { Button } from "@ui-sdk/svelte/button";
import { Checkbox, CheckboxIndicator } from "@ui-sdk/svelte/checkbox";
import { Field, FieldError, FieldLabel } from "@ui-sdk/svelte/field";
import { Input } from "@ui-sdk/svelte/input";
import { Label } from "@ui-sdk/svelte/label";
import { Tree, TreeGroup, TreeItem, TreeItemIndicator, TreeItemLabel } from "@ui-sdk/svelte/tree";
import { untrack } from "svelte";
import { desk } from "../../desk/desk.svelte.ts";
import { type DeskFile, newId } from "../../desk/file.ts";
import { counted } from "../../desk/names.ts";
import { addedIn, lostBookmarks } from "../../desk/outline.ts";
import Icon from "../../parts/Icon.svelte";
import NumberField from "../../parts/NumberField.svelte";
import { wholeProblem } from "../../parts/whole.ts";
import { type Entry, entriesOf, entryAt, openIn, withoutBookmark } from "./details.ts";

const { file }: { file: DeskFile } = $props();
const id = $props.id();
const entries = $derived(entriesOf(file));
const kept = $derived(addedIn(file));
/** Those left out, of the PDFs and added. */
const lost = $derived.by(() => {
  const found = lostBookmarks(file);
  return {
    lost: found.lost + file.bookmarks.length - kept.length,
    of: found.of + file.bookmarks.length,
  };
});

let expanded: string[] = $state.raw(untrack(() => openIn(file)));
let selected: string | null = $state(null);
let page: number | null = $state(1);
let title = $state("");
/** Whether a new one goes under the one selected. */
let under = $state(true);
/** Whether one was refused for its title. */
let untitled = $state(false);

const chosen = $derived(entryAt(entries, selected));
const why = $derived.by(() => {
  if (!chosen) {
    return "Select a bookmark to remove it, or to add one under it.";
  }
  return chosen.added ? null : "Only bookmarks added here can be removed.";
});
const problem = $derived(untitled && title.trim() === "" ? "Enter a title" : undefined);

function change(changed: DeskFile, note: string): void {
  desk.change(
    desk.files.map((other) => (other.id === changed.id ? changed : other)),
    `${note} ${file.name}`,
  );
}

function add(event: SubmitEvent): void {
  event.preventDefault();
  const name = title.trim();
  untitled = name === "";
  const target = page === null || wholeProblem(page, 1, file.pages.length) !== undefined ? null : file.pages[page - 1];
  if (untitled || !target) {
    return;
  }
  const parent = under ? chosen?.value : undefined;
  const bookmark = { id: newId(), page: target.id, title: name, ...(parent !== undefined && { parent }) };
  change({ ...file, bookmarks: [...file.bookmarks, bookmark] }, `${name} added to`);
  if (parent !== undefined && !expanded.includes(parent)) {
    expanded = [...expanded, parent];
  }
  title = "";
}

function remove(): void {
  if (chosen?.added) {
    change(withoutBookmark(file, chosen.value), `${chosen.label} removed from`);
  }
}
</script>

{#snippet rows(items: readonly Entry[])}
  {#each items as { children, label, target, value } (value)}
    <TreeItem {value} {label}>
      <TreeItemLabel>
        {#if children}
          <TreeItemIndicator><Icon name="chevron" /></TreeItemIndicator>
        {/if}
        <span>{label}</span>
        <span class="hint">{target}</span>
      </TreeItemLabel>
      {#if children}
        <TreeGroup>{@render rows(children)}</TreeGroup>
      {/if}
    </TreeItem>
  {/each}
{/snippet}

<h3 class="legend">Bookmarks</h3>
{#if lost.lost > 0}
  <p class="hint left-out">
    {lost.lost} of {counted(lost.of, "bookmark")}
    left out: what they lead to is not in the file any more.
  </p>
{/if}
{#if entries.length > 0}
  <Tree aria-label="Bookmarks" expandOnPress={false} items={entries} bind:expanded bind:value={selected}>
    {@render rows(entries)}
  </Tree>
  {#if kept.length > 0}
    <Button disabled={why !== null} focusableWhenDisabled aria-describedby={`${id}-why`} onclick={remove}>
      Remove bookmark
    </Button>
  {/if}
  {#if why !== null && (kept.length > 0 || !chosen)}
    <p class="hint" id={`${id}-why`}>{kept.length > 0 ? why : "Select a bookmark to add one under it."}</p>
  {/if}
{:else}
  <p class="hint">No bookmarks.</p>
{/if}
<form class="stack" onsubmit={add}>
  <Field invalid={problem !== undefined}>
    <FieldLabel>New bookmark</FieldLabel>
    <Input bind:value={title} />
    <FieldError>{problem}</FieldError>
  </Field>
  <NumberField label="Page" max={file.pages.length} min={1} bind:value={page} />
  {#if chosen}
    <Label>
      <Checkbox bind:checked={under}>
        <CheckboxIndicator><Icon name="check" /></CheckboxIndicator>
      </Checkbox>
      {`Under ${chosen.label}`}
    </Label>
  {/if}
  <div class="actions">
    <Button type="submit">Add bookmark</Button>
  </div>
</form>
