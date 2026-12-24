<script lang="ts">
import { SegmentedControl, SegmentedControlIndicator, SegmentedControlItem } from "@ui-sdk/svelte/segmented-control";
import { untrack } from "svelte";
import { startHere } from "../../console/panels.ts";
import { desk } from "../../desk/desk.svelte.ts";
import { outcomeOf } from "../../library.ts";
import FileSelect from "../../parts/FileSelect.svelte";
import type { PanelProps } from "../../tools.ts";
import Bookmarks from "./Bookmarks.svelte";
import { basisOf, type Details, detailsOf } from "./details.ts";
import Fields from "./Fields.svelte";
import { detailed, scope } from "./scope.svelte.ts";

type Found = { value: Details } | { why: string };

const { close: _ }: PanelProps = $props();
const files = $derived(detailed());
/** What the details are read from: they are not read again for a change. */
const key = $derived(files.map((file) => `${file.id} ${basisOf(file)?.id}`).join());

/** The details of the files that `_key` stands for, by the ids of the files. */
async function read(_key: string): Promise<Map<string, Found>> {
  const now = untrack(() => files);
  const found = await Promise.all(now.map(async (file) => await outcomeOf(detailsOf(basisOf(file)))));
  return new Map(now.flatMap(({ id }, index) => (found[index] ? [[id, found[index]]] : [])));
}
</script>

{#if files.length > 0}
  {#if desk.targets.length > 1}
    <div class="stack" {@attach startHere}>
      <SegmentedControl
        aria-label="Which files"
        value={scope.all ? "all" : "one"}
        onValueChange={(value) => {
          scope.all = value === "all";
        }}
      >
        <SegmentedControlIndicator />
        <SegmentedControlItem value="one">One file</SegmentedControlItem>
        <SegmentedControlItem value="all">All {desk.targets.length} files</SegmentedControlItem>
      </SegmentedControl>
      {#if !scope.all}
        <FileSelect
          files={desk.targets}
          value={files[0]?.id ?? ""}
          onPick={(id) => {
            scope.picked = id;
          }}
        />
      {/if}
    </div>
  {/if}
  <!-- What is half typed for one file is not for the next. -->
  {#key key}
    <svelte:boundary>
      {const found = $derived(await read(key))}
      {const items = $derived(
        files.flatMap((file) => {
          const outcome = found.get(file.id);
          return outcome && "value" in outcome ? [{ details: outcome.value, file }] : [];
        }),
      )}
      {#each files as file (file.id)}
        {const outcome = $derived(found.get(file.id))}
        {#if outcome && "why" in outcome}
          <p class="empty">Cannot read {file.name}: {outcome.why}</p>
        {/if}
      {/each}
      {#if items.length > 0}
        <Fields {items} />
        {#if files.length === 1 && items[0]}
          <Bookmarks file={items[0].file} />
        {:else}
          <p class="hint">Bookmarks are per file: choose One file to see them.</p>
        {/if}
      {/if}
      {#snippet pending()}
        <p class="empty">Loading</p>
      {/snippet}
    </svelte:boundary>
  {/key}
{:else}
  <p class="empty">No files.</p>
{/if}
