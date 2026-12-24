<script lang="ts">
import { Button } from "@ui-sdk/svelte/button";
import { onMount } from "svelte";
import PageMenu from "../console/PageMenu.svelte";
import { ready } from "../console/ready.svelte.ts";
import { lookAt } from "../editor/open.ts";
import { animate } from "../feel/motion.ts";
import Icon from "../parts/Icon.svelte";
import { pickFiles } from "../parts/picker.ts";
import { desk } from "./desk.svelte.ts";
import type { Drop } from "./drop.ts";
import { isEmpty } from "./empty.ts";
import { keepFocus, reveal } from "./focus.ts";
import { keeper } from "./keep.svelte.ts";
import RemoveAll from "./RemoveAll.svelte";
import { makeSample } from "./sample.ts";
import { type Drag, Strips, StripsLasso } from "./strips.ts";
import Tray from "./Tray.svelte";

onMount(animate);

function drop(drag: Drag, at: Drop): void {
  if (drag.kind === "pages") {
    if (at.kind === "pages") {
      desk.moveTo(at.place, drag.ids, "drop");
    } else if (at.kind === "new") {
      desk.moveTo(null, drag.ids, "drop");
    }
  } else if (at.kind === "order") {
    desk.moveFile(drag.file, at.before, "drop");
  } else if (at.kind === "append") {
    desk.append(drag.file, at.file);
  }
}

$effect(() => {
  const { made } = desk;
  if (made) {
    reveal(made.page, made.focus);
  }
});

const strips = $derived(
  desk.files.map((file) => ({ id: file.id, pages: file.pages, shut: desk.whyShut(file) !== null })),
);

async function trySample(): Promise<void> {
  await desk.run("Drawing a sample", async (job) => {
    desk.add([await makeSample(job)]);
  });
}
</script>

<svelte:document
  onclick={({ target }) => {
    if (isEmpty(target)) {
      desk.select([]);
    }
  }}
/>

<Strips
  class="desk select-none"
  data-empty={desk.empty ? "" : undefined}
  over={desk.over}
  {strips}
  selected={desk.selected}
  onSelectedChange={(selected: string[]) => desk.select(selected)}
  onDropped={drop}
  onFocused={(page: string) => {
    desk.at = page;
  }}
  onOpen={lookAt}
  {@attach keepFocus(".tray-menu", ".add-key", ".console .key")}
>
  {#each desk.files as file (file.id)}
    <Tray {file} />
  {/each}
  {#each desk.opening as waiting (waiting)}
    <p class="opening">Opening {waiting.name}</p>
  {/each}
  {#if desk.empty}
    <div class="empty-desk">
      <h2>Add PDFs or images to get started</h2>
      <p class="hint">
        <span class="by-mouse">Drop PDFs, JPEGs or PNGs anywhere.</span>
        <span class="by-touch">Tap Add files for PDFs, JPEGs or PNGs.</span>
        Everything stays on this device.
      </p>
      <div class="actions">
        <Button
          class="add-key"
          data-variant="solid"
          disabled={ready.why !== null}
          focusableWhenDisabled
          onclick={() => pickFiles()}
        >
          <Icon name="add" />
          Add files
        </Button>
        <Button disabled={desk.job !== null || ready.why !== null} focusableWhenDisabled onclick={trySample}
          >Try a sample</Button
        >
      </div>
      <!-- There also without text, so that nothing moves. -->
      <p class="keeping">
        {#if keeper.refusal !== null}
          {keeper.refusal}
        {:else if keeper.wanted && keeper.state === "on"}
          Files you add are kept in this browser until you remove them. The pin
          <Icon name="pin" />
          at the top switches that off.
        {/if}
      </p>
    </div>
  {:else}
    <Button class="new-file w-full" onclick={() => pickFiles()}>
      <Icon name="blank" />
      <span class="by-mouse">Drop pages here to make a new file, or click to add files</span>
      <span class="by-touch">Tap to add files</span>
    </Button>
    <PageMenu />
    <StripsLasso class="lasso" />
  {/if}
  <RemoveAll />
</Strips>
