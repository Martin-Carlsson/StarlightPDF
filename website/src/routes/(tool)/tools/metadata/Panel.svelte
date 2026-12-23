<script lang="ts">
import { Button } from "@ui-sdk/svelte/button";
import type { PdfInput } from "../../inputs.svelte.ts";
import { outcomeOf } from "../../library.ts";
import Icon from "../../parts/Icon.svelte";
import InputPicker from "../../parts/InputPicker.svelte";
import { workspace } from "../../workspace.svelte.ts";
import { type Draft, readDraft } from "./draft.svelte.ts";
import Editor from "./Editor.svelte";

/** Kept while the user looks at another file. */
const drafts = new WeakMap<PdfInput, Promise<Draft>>();
const input = $derived(workspace.current);

async function draftOf(file: PdfInput): Promise<Draft> {
  const draft = drafts.get(file) ?? readDraft(file);
  drafts.set(file, draft);
  return await draft;
}

/** Unlocked, `file` has no Unlock button: the file picker takes the focus. */
async function unlock(file: PdfInput, button: HTMLElement): Promise<void> {
  const picker = button.closest("[role=tabpanel]")?.querySelector<HTMLElement>("[data-slot=select-trigger]");
  await workspace.unlock(file);
  if (!file.locked) {
    picker?.focus();
  }
}
</script>

<InputPicker />
{#if input?.locked}
  <p>This file is locked.</p>
  <Button onclick={async (event) => unlock(input, event.currentTarget as HTMLElement)}
    ><Icon name="unlock" /> Unlock</Button
  >
{:else if input}
  {#key input}
    <svelte:boundary>
      {const draft = $derived(await outcomeOf(draftOf(input)))}
      {#if "why" in draft}
        <p class="empty">Cannot read the file: {draft.why}</p>
      {:else}
        <Editor draft={draft.value} {input} />
      {/if}
      {#snippet pending()}
        <p class="empty">Loading</p>
      {/snippet}
    </svelte:boundary>
  {/key}
{/if}
