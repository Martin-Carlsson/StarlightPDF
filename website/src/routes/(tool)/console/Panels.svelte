<script lang="ts">
import {
  AlertDialog,
  AlertDialogBackdrop,
  AlertDialogClose,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogTitle,
} from "@ui-sdk/svelte/alert-dialog";
import { Button } from "@ui-sdk/svelte/button";
import type { DialogContentState } from "@ui-sdk/svelte/dialog";
import { Popover, PopoverClose, PopoverContent, type PopoverContentState, PopoverTitle } from "@ui-sdk/svelte/popover";
import Icon from "../parts/Icon.svelte";
import Tip from "../parts/Tip.svelte";
import { type PanelTool, TOOLS } from "../tools.ts";
import { awaitStart, keyOf, leaving, popover } from "./panels.ts";
import { titleOf } from "./target.ts";

/** Whether the popover is open. */
let { open = $bindable(false) }: { open?: boolean } = $props();
/** The id of the tool whose panel is open, or was last. */
let shown = $state<string | null>(null);
</script>

{#snippet panel(tool: PanelTool, close: () => void)}
  <div class="panel-body">
    <svelte:boundary>
      {const Panel = $derived((await tool.load()).default)}
      <Panel {close} />
      {#snippet pending()}
        <p class="empty">Loading</p>
      {/snippet}
      {#snippet failed(_, reset)}
        <p class="empty">Cannot show this tool.</p>
        <Button onclick={reset}>Try again</Button>
      {/snippet}
    </svelte:boundary>
  </div>
{/snippet}

<!-- Not bound to `open`: that reaches it only with Svelte's next update, which on a slow device may come once another panel
  is asked for, and that one is then lost. -->
<Popover
  controller={popover}
  modal={false}
  presentation="auto"
  onPayloadChange={(tool) => {
    shown = TOOLS.find((each) => each === tool)?.id ?? null;
    awaitStart();
  }}
  onOpenChange={(opened, details) => {
    if (opened) {
      awaitStart();
    }
    // The desk stays live beside it.
    if (!opened && (details.reason === "focus-out" || details.reason === "outside-press")) {
      details.cancel();
      return;
    }
    open = opened;
  }}
>
  <!-- A panel takes the focus once it has loaded (startHere). -->
  <PopoverContent
    class="panel"
    align="start"
    anchor={shown ? keyOf(shown) : null}
    initialFocus="none"
    data-tool={shown}
  >
    {#snippet children({ payload }: PopoverContentState<PanelTool>)}
      {#if payload}
        <header class="panel-header">
          <PopoverTitle>{titleOf(payload)}</PopoverTitle>
          <Tip label="Close">
            {#snippet trigger(props: Record<string, unknown>)}
              <PopoverClose {...props}><Icon name="close" /></PopoverClose>
            {/snippet}
          </Tip>
        </header>
        {@render panel(payload, () => popover.close())}
      {/if}
    {/snippet}
  </PopoverContent>
</Popover>

<AlertDialog controller={leaving}>
  <AlertDialogBackdrop />
  <AlertDialogContent>
    {#snippet children({ payload }: DialogContentState<{ from: PanelTool; to: PanelTool }>)}
      {#if payload}
        <AlertDialogTitle>Leave {payload.from.label}?</AlertDialogTitle>
        <AlertDialogDescription>What you typed there is not applied yet and will be lost.</AlertDialogDescription>
        <div class="actions">
          <AlertDialogClose>Stay</AlertDialogClose>
          <AlertDialogClose data-variant="destructive" value="confirm">Open {payload.to.label}</AlertDialogClose>
        </div>
      {/if}
    {/snippet}
  </AlertDialogContent>
</AlertDialog>
