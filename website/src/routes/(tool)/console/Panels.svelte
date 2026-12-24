<script lang="ts">
import { Button } from "@ui-sdk/svelte/button";
import { Popover, PopoverClose, PopoverContent, type PopoverContentState, PopoverTitle } from "@ui-sdk/svelte/popover";
import Icon from "../parts/Icon.svelte";
import Tip from "../parts/Tip.svelte";
import type { PanelTool } from "../tools.ts";
import { awaitStart, popover } from "./panels.ts";
import { titleOf } from "./target.ts";

/** Whether the popover is open. */
let { open = $bindable(false) }: { open?: boolean } = $props();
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

<Popover
  bind:open
  controller={popover}
  modal={false}
  presentation="auto"
  onPayloadChange={awaitStart}
  onOpenChange={(opened, details) => {
    if (opened) {
      awaitStart();
    }
    // The desk stays live beside it.
    if (!opened && (details.reason === "focus-out" || details.reason === "outside-press")) {
      details.cancel();
    }
  }}
>
  <!-- A panel takes the focus once it has loaded (startHere). -->
  <PopoverContent class="panel" initialFocus="none" data-tool={popover.getPayload()?.id}>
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
