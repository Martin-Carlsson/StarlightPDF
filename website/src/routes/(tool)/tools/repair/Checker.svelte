<script lang="ts">
import { announce } from "@ui-sdk/core";
import { Button } from "@ui-sdk/svelte/button";
import { tick, untrack } from "svelte";
import type { SvelteMap } from "svelte/reactivity";
import type { PdfInput } from "../../inputs.svelte.ts";
import type { Job } from "../../job.svelte.ts";
import { baseName, outcomeOf } from "../../library.ts";
import ActionKey from "../../parts/ActionKey.svelte";
import Icon from "../../parts/Icon.svelte";
import { workspace } from "../../workspace.svelte.ts";
import { check, placeOf, type Report, repair, summaryOf } from "./report.ts";

interface Props {
  input: PdfInput;
  saved: SvelteMap<PdfInput, Report>;
}

type Outcome = Awaited<ReturnType<typeof outcomeOf<Report>>>;

const { input, saved }: Props = $props();
let list: HTMLElement | undefined = $state();
/** Of a save before the file was picked again. */
const before = untrack(() => saved.get(input));

/** What is known of the file, announced if its panel shows. */
async function examine(file: PdfInput): Promise<Outcome> {
  const outcome = await outcomeOf(before ? Promise.resolve(before) : check(file));
  await tick();
  if (untrack(() => list)?.checkVisibility()) {
    announce(`${file.name}: ${"why" in outcome ? outcome.why : summaryOf(outcome.value)}`);
  }
  return outcome;
}

const found = $derived.by(() => {
  if (input.locked) {
    return null;
  }
  const repaired = saved.get(input);
  return repaired === undefined || repaired === before ? examine(input) : { value: repaired };
});

async function save(job: Job): Promise<void> {
  // The prop follows the file picker.
  const file = input;
  const { blob, found: all } = await repair(job, file);
  saved.set(file, all);
  workspace.addResult(`${baseName(file.name)}-repaired.pdf`, blob, { password: file.password });
  // Replaces the announcement of the result, so it tells of both.
  announce(`Clean copy added, ${summaryOf(all)}`);
}

/** Unlocked, `file` has no Unlock button: the key after it takes the focus. */
async function unlock(file: PdfInput, button: HTMLElement): Promise<void> {
  const next = button.nextElementSibling as HTMLElement | null;
  await workspace.unlock(file);
  if (!file.locked) {
    next?.focus();
  }
}
</script>

{#if input.locked}
  <Button onclick={async (event) => unlock(input, event.currentTarget as HTMLElement)}
    ><Icon name="unlock" /> Unlock</Button
  >
{:else}
  <div bind:this={list}>
    <svelte:boundary>
      {const checked = $derived(await found)}
      {#if checked && "why" in checked}
        <p class="empty">Cannot check the file: {checked.why}</p>
      {:else if checked}
        <div class="stack">
          <p>{summaryOf(checked.value)}</p>
          {#if checked.value.problems.length > 0}
            <ul class="stack">
              {#each checked.value.problems as problem (problem)}
                <li>
                  <p>{problem.message}</p>
                  <p class="hint">{placeOf(problem)}</p>
                </li>
              {/each}
              {#if checked.value.dropped > 0}
                <li>{checked.value.dropped} more</li>
              {/if}
            </ul>
          {/if}
        </div>
      {/if}
      {#snippet pending()}
        <p class="empty">Checking</p>
      {/snippet}
    </svelte:boundary>
  </div>
{/if}
<ActionKey icon="repair" label="Save clean copy" primary task={save} />
