<script lang="ts">
import { Button } from "@ui-sdk/svelte/button";
import { formatFileSize } from "@ui-sdk/svelte/file-input";
import { Meter, MeterIndicator, MeterTrack } from "@ui-sdk/svelte/meter";
import { type Result, workspace } from "../workspace.svelte.ts";
import { zip } from "../zip.ts";
import { focusNext } from "./focus.ts";
import Icon from "./Icon.svelte";

const PERCENT = new Intl.NumberFormat("en", { style: "percent" });

let heading: HTMLElement;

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
    heading.focus();
  });
  workspace.removeResult(result);
}
</script>

<section class="tray" aria-labelledby="output-tray">
  <header>
    <h2 bind:this={heading} class="legend" id="output-tray" tabindex="-1">Output</h2>
    <span class="led" data-on={workspace.results.length > 0 || undefined}></span>
  </header>
  <div class="well">
    {#if workspace.results.length === 0}
      <p class="empty">Results land here.</p>
    {:else}
      <ul class="chips">
        {#each workspace.results as result (result.id)}
          <li class="chip result">
            <span class="chip-name" title={result.name}>{result.name}</span>
            <span class="chip-note">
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
            <span class="actions">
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
    {/if}
  </div>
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
