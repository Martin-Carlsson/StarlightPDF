<script lang="ts">
import { Button } from "@ui-sdk/svelte/button";
import { Progress, ProgressIndicator, ProgressLabel, ProgressTrack } from "@ui-sdk/svelte/progress";
import type { Input, PdfInput } from "../inputs.svelte.ts";
import { workspace } from "../workspace.svelte.ts";
import AddFiles from "./AddFiles.svelte";
import { focusNext } from "./focus.ts";
import Icon from "./Icon.svelte";
import { picker } from "./picker.ts";
import Thumbnail from "./Thumbnail.svelte";

/** Unlocked, `input` has no Unlock button: its Remove button takes the focus. */
async function unlock(input: PdfInput, button: HTMLElement): Promise<void> {
  const next = button.nextElementSibling as HTMLElement | null;
  await workspace.unlock(input);
  if (!input.locked) {
    next?.focus();
  }
}

function remove(input: Input, button: HTMLElement): void {
  focusNext(button, () => {
    picker.focus();
  });
  workspace.remove(input);
}
</script>

<section class="tray" aria-labelledby="input-tray">
  <header>
    <h2 class="legend" id="input-tray">Input</h2>
    <AddFiles />
  </header>
  {#if workspace.inputs.length + workspace.opening.length > 0}
    <ul class="entries">
      {#each workspace.inputs as input (input.id)}
        <li class="entry">
          <Thumbnail file={input} />
          <span class="entry-text">
            <span class="entry-name" title={input.name}>{input.name}</span>
            {#if input.kind === "pdf"}
              <span class="entry-note">
                {#if input.locked}
                  Locked
                {:else}
                  {input.pages}
                  {input.pages === 1 ? "page" : "pages"}{input.encrypted ? ", encrypted" : ""}
                {/if}
              </span>
            {/if}
          </span>
          <span class="entry-keys">
            {#if input.kind === "pdf" && input.locked}
              <Button
                aria-label={`Unlock ${input.name}`}
                onclick={async (event) => unlock(input, event.currentTarget as HTMLElement)}
              >
                <Icon name="unlock" />
              </Button>
            {/if}
            <Button
              aria-label={`Remove ${input.name}`}
              onclick={(event) => remove(input, event.currentTarget as HTMLElement)}
            >
              <Icon name="close" />
            </Button>
          </span>
        </li>
      {/each}
      {#each workspace.opening as file (file)}
        <li class="entry">
          <span class="thumb"><span class="page-image"></span></span>
          <Progress value={null}>
            <ProgressLabel class="entry-name" title={file.name}>Opening {file.name}</ProgressLabel>
            <ProgressTrack><ProgressIndicator /></ProgressTrack>
          </Progress>
        </li>
      {/each}
    </ul>
  {/if}
</section>
