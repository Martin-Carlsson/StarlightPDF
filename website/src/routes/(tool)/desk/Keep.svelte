<script lang="ts">
import {
  AlertDialog,
  AlertDialogBackdrop,
  AlertDialogClose,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogTitle,
} from "@ui-sdk/svelte/alert-dialog";
import { Label } from "@ui-sdk/svelte/label";
import { Switch, SwitchThumb } from "@ui-sdk/svelte/switch";
import { onMount, tick } from "svelte";
import { editor } from "../editor/open.ts";
import { keptReports } from "../tools/repair/reports.svelte.ts";
import { desk } from "./desk.svelte.ts";
import { keeper } from "./keep.svelte.ts";
import { removal } from "./remove-all.ts";

// Switches whether the browser remembers the files, says why if it cannot, and removes them all.

/** The id of what the switch is about. */
const { about }: { about: string } = $props();
const uid = $props.id();
const remembers = $derived(keeper.wanted && keeper.state !== "none");
const note = $derived(keeper.refusal ?? (remembers ? null : "Files are gone once you close this page."));

// Prerendered, the switch's hidden input has a style attribute, which the CSP blocks.
let mounted = $state(false);
onMount(() => {
  mounted = true;
  keeper.start();
});

$effect(() => {
  // Read here, so that a change of any runs this again.
  if (desk.files && desk.rows && keptReports() && keeper.state === "on") {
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
    if (keeper.loses || (editor.getPayload()?.edits.length ?? 0) > 0) {
      event.preventDefault();
    }
  }}
/>

<Label class="keep-switch">
  {#if mounted}
    <Switch
      aria-describedby={note === null ? about : `${uid}-note`}
      checked={remembers}
      disabled={keeper.state === "none"}
      onCheckedChange={(on: boolean) => keeper.turn(on)}
    >
      <SwitchThumb />
    </Switch>
  {:else}
    <!-- As large, so that nothing moves. -->
    <span data-slot="switch"></span>
  {/if}
  Remember my files in this browser
</Label>
{#if note !== null}
  <p id={`${uid}-note`} class="keep-note" data-refused={keeper.refusal === null ? undefined : ""}>{note}</p>
{/if}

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
