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
import Tip from "../parts/Tip.svelte";
import { keptReports } from "../tools/repair/reports.svelte.ts";
import { desk } from "./desk.svelte.ts";
import { keeper } from "./keep.svelte.ts";

// Says whether the browser remembers the files, switches that, and removes them all.

const uid = $props.id();
const remembers = $derived(keeper.wanted && keeper.state !== "none");
/** What the files wait for, if not remembered though they are to be; null if they are. */
const refusal = $derived.by(() => {
  if (keeper.state === "none") {
    return "This browser cannot remember files: download them before you close this page.";
  }
  if (keeper.state === "elsewhere" && keeper.wanted) {
    return "Open in another tab: files here are remembered once it is closed.";
  }
  return keeper.missing;
});
const told = $derived(
  remembers
    ? "Nothing is uploaded. Passwords are not remembered."
    : "Nothing is uploaded. Files are gone once you close this page.",
);
/** Why the files cannot be removed now; null if they can. */
const busy = $derived(desk.busy ?? (desk.opening.length > 0 || keeper.busy ? "Busy: files are being read" : null));
let asks = $state(false);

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

<div class="keep-strip" data-keeping={keeper.state}>
  <Label>
    {#if mounted}
      <Switch
        aria-describedby={`${uid}-told`}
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
  <p id={`${uid}-told`} class="hint">{refusal ?? told}</p>
  {#if keeper.saving}
    <span class="keep-saving">Saving…</span>
  {/if}
  {#if desk.files.length > 0 || keeper.holds}
    <Tip
      class="remove-all-key"
      label="Remove all files"
      onclick={() => {
        asks = true;
      }}
      plain
      why={busy}
    >
      Remove all files
    </Tip>
  {/if}
</div>

<AlertDialog
  bind:open={asks}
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
      This removes them from this page{keeper.state === "on" ? " and from this browser" : ""}. It cannot be undone.
    </AlertDialogDescription>
    <div class="actions">
      <AlertDialogClose>Cancel</AlertDialogClose>
      <AlertDialogClose data-variant="destructive" value="confirm">Remove all</AlertDialogClose>
    </div>
  </AlertDialogContent>
</AlertDialog>
