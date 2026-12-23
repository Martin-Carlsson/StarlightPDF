<script lang="ts">
import { Button } from "@ui-sdk/svelte/button";
import { formatFileSize } from "@ui-sdk/svelte/file-input";
import { Meter, MeterIndicator, MeterTrack } from "@ui-sdk/svelte/meter";
import type { Result } from "../result.svelte.ts";
import { workspace } from "../workspace.svelte.ts";
import { zip } from "../zip.ts";
import { focusNext } from "./focus.ts";
import Icon from "./Icon.svelte";
import { picker } from "./picker.ts";
import Thumbnail from "./Thumbnail.svelte";

let list: HTMLElement | undefined = $state();
let count = workspace.results.length;
// Shows a new result, which many pages or files may have pushed off the screen.
$effect(() => {
  const now = workspace.results.length;
  if (now > count) {
    list?.lastElementChild?.scrollIntoView({ block: "nearest" });
  }
  count = now;
});

const PERCENT = new Intl.NumberFormat("en", { style: "percent" });

function download(name: string, blob: Blob): void {
  const link = document.createElement("a");
  link.href = URL.createObjectURL(blob);
  link.download = name;
  link.click();
  URL.revokeObjectURL(link.href);
}

function reuse({ blob, name }: Result): void {
  workspace.add([new File([blob], name, { type: blob.type })]);
}

function remove(result: Result, button: HTMLElement): void {
  focusNext(button, () => {
    picker.focus();
  });
  workspace.removeResult(result);
}
</script>

{#if workspace.results.length > 0}
  <section class="tray" aria-labelledby="output-tray">
    <h2 class="legend" id="output-tray">Output</h2>
    <ul bind:this={list} class="entries">
      {#each workspace.results as result (result.id)}
        <li class="entry result">
          <Thumbnail file={result} />
          <span class="entry-text">
            <span class="entry-name" title={result.name}>{result.name}</span>
            <span class="entry-note">
              {formatFileSize(result.blob.size)}
              {#if result.before !== undefined}
                of {formatFileSize(result.before)}
              {/if}
            </span>
            {#if result.before !== undefined}
              <Meter
                aria-label={`Size of ${result.name} against the original`}
                max={Math.max(result.before, result.blob.size)}
                value={result.blob.size}
                getValueLabel={() => PERCENT.format(result.blob.size / (result.before ?? 1))}
              >
                <MeterTrack><MeterIndicator /></MeterTrack>
              </Meter>
            {/if}
          </span>
          <span class="entry-keys">
            <Button aria-label={`Download ${result.name}`} onclick={() => download(result.name, result.blob)}>
              <Icon name="download" />
            </Button>
            {#if result.blob.type === "application/pdf"}
              <Button aria-label={`Use ${result.name} as input`} onclick={() => reuse(result)}>
                <Icon name="use" />
              </Button>
            {/if}
            <Button
              aria-label={`Discard ${result.name}`}
              onclick={(event) => remove(result, event.currentTarget as HTMLElement)}
            >
              <Icon name="close" />
            </Button>
          </span>
        </li>
      {/each}
    </ul>
    {#if workspace.results.length > 1}
      <Button
        data-variant="solid"
        disabled={workspace.job !== null}
        focusableWhenDisabled
        onclick={async () =>
          workspace.run("Download all", async (job) => download("starlightpdf.zip", await zip(workspace.results, job)))}
      >
        <Icon name="download" />
        Download all
      </Button>
    {/if}
  </section>
{/if}
