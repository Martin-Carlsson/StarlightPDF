<script lang="ts">
import {
  AlertDialog,
  AlertDialogBackdrop,
  AlertDialogClose,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogTitle,
} from "@ui-sdk/svelte/alert-dialog";
import { Toggle } from "@ui-sdk/svelte/toggle";
import { Tooltip, TooltipContent, TooltipTrigger } from "@ui-sdk/svelte/tooltip";
import { onMount, tick } from "svelte";
import { editor } from "../editor/open.ts";
import Icon from "../parts/Icon.svelte";
import { keptReports } from "../tools/repair/reports.svelte.ts";
import { desk } from "./desk.svelte.ts";
import { toldForms } from "./forms.svelte.ts";
import { keeper } from "./keep.svelte.ts";
import { removal } from "./remove-all.ts";

// The key that switches whether the browser remembers the files, and says why if it cannot; and what removes them all.

const LABEL = "Remember my files in this browser";
const remembers = $derived(keeper.wanted && keeper.state !== "none");

onMount(() => keeper.start());

function turn(on: boolean): void {
  keeper.turn(on);
  // A finger gets no tooltip.
  desk.note = on ? "Files are remembered in this browser" : "Files are gone once you close this page";
}

$effect(() => {
  // Read here, so that a change of any runs this again.
  if (desk.files && desk.rows && keptReports() && toldForms() && keeper.state === "on") {
    keeper.changed();
  }
});

async function removeAll(): Promise<void> {
  await keeper.clear();
  await tick();
  if (document.activeElement === document.body) {
    document.querySelector<HTMLElement>(".add-key")?.focus({ preventScroll: true });
  }
}
</script>

<svelte:window
  onbeforeunload={(event) => {
    if (keeper.loses || (editor.getPayload()?.count ?? 0) > 0) {
      event.preventDefault();
    }
  }}
/>

<Tooltip type="description">
  <TooltipTrigger aria-label={LABEL}>
    {#snippet render({ props })}
      <Toggle
        {...props}
        class={["keep-key", keeper.keeps && "kept"]}
        data-refused={keeper.refusal === null ? undefined : ""}
        data-slot="toggle"
        disabled={keeper.state === "none"}
        focusableWhenDisabled
        pressed={remembers}
        onPressedChange={turn}
      >
        <Icon name={remembers ? "pin" : "unpin"} />
      </Toggle>
    {/snippet}
  </TooltipTrigger>
  <TooltipContent>{LABEL}: {remembers ? "on" : "off"}. {keeper.status}</TooltipContent>
</Tooltip>

<AlertDialog
  controller={removal}
  onOpenChange={(opened, { returnValue }) => {
    if (!opened && returnValue === "confirm") {
      removeAll();
    }
  }}
>
  <AlertDialogBackdrop />
  <AlertDialogContent>
    <AlertDialogTitle>Remove all files?</AlertDialogTitle>
    <AlertDialogDescription>
      {#if keeper.state === "elsewhere" && keeper.wanted}
        This removes them from this page only: what this browser remembers belongs to the other tab.
      {:else if keeper.isNewer}
        This removes them from this page only: what this browser remembers is kept for the newer version of it.
      {:else}
        This removes them from this page{keeper.state === "on" || keeper.holds ? " and from this browser" : ""}.
      {/if}
      It cannot be undone.
    </AlertDialogDescription>
    <div class="actions">
      <AlertDialogClose>Cancel</AlertDialogClose>
      <AlertDialogClose data-variant="destructive" value="confirm">Remove all</AlertDialogClose>
    </div>
  </AlertDialogContent>
</AlertDialog>
