<script lang="ts">
import { FileInput, FileInputDropzone } from "@ui-sdk/svelte/file-input";
import { onMount } from "svelte";
import { desk } from "../desk/desk.svelte.ts";
import { aimAt, TYPES, takeIn, WRONG } from "./aim.ts";
import { picker, placeAsked } from "./picker.ts";

// Takes files picked, and those dropped anywhere on the page.

// Prerendered, its hidden input has a style attribute, which the CSP blocks.
let mounted = $state(false);
onMount(() => {
  mounted = true;
});

/** What the drop would do, as text. */
let told = $state("Drop to add");

function dragOver(event: DragEvent): void {
  const types = [...(event.dataTransfer?.items ?? [])].filter(({ kind }) => kind === "file").map(({ type }) => type);
  if (types.length === 0) {
    return;
  }
  if (event.type === "dragenter" && event.dataTransfer) {
    // UI SDK does so for a dragover only; if files are let go of before one comes, the browser would open them.
    event.preventDefault();
    event.dataTransfer.dropEffect = "copy";
  }
  const point = { x: event.clientX, y: event.clientY };
  // A type that the browser does not know is empty.
  if (types.every((type) => type !== "" && !TYPES.has(type))) {
    desk.over = { drop: null };
    told = WRONG;
    return;
  }
  const aim = aimAt(point, types);
  desk.over = { drop: aim.drop };
  ({ told } = aim);
}

function drop(files: readonly File[], event: DragEvent): void {
  const { drop: at, refused } = aimAt(
    { x: event.clientX, y: event.clientY },
    files.map(({ type }) => type),
  );
  desk.over = null;
  if (refused === null) {
    takeIn(files, at?.place, at?.end);
  } else {
    desk.turnAway(
      files.map(({ name }) => name),
      `${refused}.`,
    );
  }
}

function leave(event: DragEvent): void {
  if (event.relatedTarget === null) {
    desk.over = null;
  }
}
</script>

<svelte:window ondragenter={dragOver} ondragleave={leave} ondragover={dragOver} />

{#if mounted}
  <FileInput
    accept={[".pdf", ".jpg", ".jpeg", ".png"]}
    announcement={() => null}
    class="file-picker"
    controller={picker}
    multiple
    onReject={(rejected) => {
      desk.over = null;
      desk.turnAway(
        rejected.map(({ file }) => file.name),
        "This is not a PDF, JPEG or PNG.",
      );
    }}
    onValueChange={(_, details) => {
      details.cancel();
      if (details.event instanceof DragEvent) {
        drop(details.added, details.event);
      } else {
        desk.add(details.added, placeAsked());
      }
    }}
    value={[]}
  >
    <FileInputDropzone class="drop-overlay" target="document">
      <span class="drop-told">{told}</span>
    </FileInputDropzone>
  </FileInput>
{/if}
