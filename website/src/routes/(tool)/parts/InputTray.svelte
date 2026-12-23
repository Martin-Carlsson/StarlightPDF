<script lang="ts">
import { Button } from "@ui-sdk/svelte/button";
import { createFileInputController, FileInput, FileInputDropzone, FileInputTrigger } from "@ui-sdk/svelte/file-input";
import { toast } from "@ui-sdk/svelte/toast";
import { onMount } from "svelte";
import type { Input, PdfInput } from "../inputs.svelte.ts";
import { workspace } from "../workspace.svelte.ts";
import { focusNext } from "./focus.ts";
import Icon from "./Icon.svelte";

const picker = createFileInputController();
// Prerendered, its hidden input has a style attribute, which the CSP blocks.
let mounted = $state(false);
onMount(() => {
  mounted = true;
});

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
    <span class="led" data-on={workspace.opening > 0 || workspace.inputs.length > 0 || undefined}></span>
  </header>
  <div class="well">
    {#if workspace.inputs.length === 0}
      <p class="empty">Drop PDFs, JPEGs or PNGs anywhere. Everything stays on this device.</p>
    {:else}
      <ul class="chips">
        {#each workspace.inputs as input (input.id)}
          <li class="chip">
            <span class="chip-name" title={input.name}>{input.name}</span>
            {#if input.kind === "pdf"}
              {#if input.locked}
                <Button
                  aria-label={`Unlock ${input.name}`}
                  onclick={async (event) => unlock(input, event.currentTarget as HTMLElement)}
                >
                  <Icon name="lock" />
                </Button>
              {:else}
                <span class="chip-note">
                  {input.pages}
                  {input.pages === 1 ? "page" : "pages"}
                  {#if input.encrypted}
                    <span class="badge"><Icon name="lock" /> Encrypted</span>
                  {/if}
                </span>
              {/if}
            {:else}
              <span class="chip-note">Image</span>
            {/if}
            <Button
              aria-label={`Remove ${input.name}`}
              onclick={(event) => remove(input, event.currentTarget as HTMLElement)}
            >
              <Icon name="close" />
            </Button>
          </li>
        {/each}
      </ul>
    {/if}
  </div>
  <div class="picker">
    {#if mounted}
      <FileInput
        accept={[".pdf", ".jpg", ".jpeg", ".png"]}
        announcement={() => null}
        controller={picker}
        multiple
        onReject={(rejected) => {
          toast.error(`Not a PDF, JPEG or PNG: ${rejected.map(({ file }) => file.name).join(", ")}`);
        }}
        onValueChange={(_, details) => {
          details.cancel();
          workspace.add(details.added);
        }}
        value={[]}
      >
        <FileInputDropzone class="drop-overlay" target="document">Drop to add</FileInputDropzone>
        <FileInputTrigger><Icon name="add" /> Add files</FileInputTrigger>
      </FileInput>
    {/if}
  </div>
</section>
