<script lang="ts">
import { announce } from "@ui-sdk/core";
import { Button } from "@ui-sdk/svelte/button";
import { Field, FieldLabel } from "@ui-sdk/svelte/field";
import { Input } from "@ui-sdk/svelte/input";
import { Tree, TreeGroup, TreeItem, TreeItemIndicator, TreeItemLabel } from "@ui-sdk/svelte/tree";
import type { PdfInput } from "../../inputs.svelte.ts";
import { baseName } from "../../library.ts";
import ActionKey from "../../parts/ActionKey.svelte";
import Icon from "../../parts/Icon.svelte";
import NumberField from "../../parts/NumberField.svelte";
import { workspace } from "../../workspace.svelte.ts";
import { apply, type Draft, type Entry, FIELDS } from "./draft.svelte.ts";

interface Props {
  draft: Draft;
  input: PdfInput;
}

const { draft, input }: Props = $props();
const entries = $derived(draft.entries);
let page: number | null = $state(1);
let title = $state("");

function add(event: SubmitEvent): void {
  event.preventDefault();
  if (title !== "" && page !== null) {
    draft.added = [...draft.added, { page, title }];
    announce(`${title} added, page ${page}`);
    title = "";
  }
}

function undo(): void {
  const last = draft.added.at(-1);
  draft.added = draft.added.slice(0, -1);
  announce(`${last?.title} removed`);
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

<div class="fields">
  {#each FIELDS as { key, label } (key)}
    <Field>
      <FieldLabel>{label}</FieldLabel>
      <Input bind:value={draft.fields[key]} />
    </Field>
  {/each}
</div>
<p class="hint">Changes the information dictionary only, not XMP metadata.</p>
<h3 class="legend">Bookmarks</h3>
{#if entries.length > 0}
  <Tree aria-label="Bookmarks" mode="none" items={entries} defaultExpanded={draft.open}> {@render rows(entries)} </Tree>
{:else}
  <p class="hint">No bookmarks.</p>
{/if}
<form class="stack" onsubmit={add}>
  <div class="row">
    <Field>
      <FieldLabel>New bookmark</FieldLabel>
      <Input bind:value={title} />
    </Field>
    <NumberField label="Page" max={draft.pages} min={1} bind:value={page} />
  </div>
  <div class="row">
    <Button type="submit" disabled={title === "" || page === null} focusableWhenDisabled>Add bookmark</Button>
    <Button disabled={draft.added.length === 0} focusableWhenDisabled onclick={undo}>Undo</Button>
  </div>
</form>
<ActionKey
  icon="metadata"
  label="Save"
  primary
  task={async (job) => {
    // The prop follows the file picker.
    const file = input;
    const blob = await apply(job, file, draft);
    workspace.addResult(`${baseName(file.name)}-edited.pdf`, blob, { password: file.password });
  }}
/>

<style>
.fields {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(100%, 16rem), 1fr));
  gap: 1rem;
  width: min(100%, 44rem);
}

.row {
  display: flex;
  flex-wrap: wrap;
  gap: 0.75rem 1rem;
}
</style>
