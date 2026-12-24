<script lang="ts">
import { Button } from "@ui-sdk/svelte/button";
import {
  createDialogController,
  Dialog,
  DialogBackdrop,
  DialogClose,
  DialogContent,
  DialogTitle,
} from "@ui-sdk/svelte/dialog";
import { formatShortcut } from "@ui-sdk/svelte/shortcuts";
import { Tooltip, TooltipContent, TooltipShortcut, TooltipTrigger } from "@ui-sdk/svelte/tooltip";
import { onMount } from "svelte";
import Icon from "../parts/Icon.svelte";
import Scroll from "../parts/Scroll.svelte";
import Tip from "../parts/Tip.svelte";
import { listen, shortcutsOf } from "./shortcuts.ts";

// The key that shows the shortcuts, and what runs them.
const dialog = createDialogController();
function show(): void {
  dialog.open();
}

onMount(() => listen(show));
</script>

<Tooltip shortcut="?">
  <TooltipTrigger aria-label="Keyboard shortcuts">
    {#snippet render({ props })}
      <Button {...props} class="shortcuts-key" aria-haspopup="dialog" onclick={show}><Icon name="keyboard" /></Button>
    {/snippet}
  </TooltipTrigger>
  <TooltipContent>
    Keyboard shortcuts
    <TooltipShortcut />
  </TooltipContent>
</Tooltip>
<Dialog controller={dialog}>
  <DialogBackdrop />
  <DialogContent class="shortcuts">
    <header class="panel-header">
      <DialogTitle>Keyboard shortcuts</DialogTitle>
      <Tip label="Close">
        {#snippet trigger(props: Record<string, unknown>)}
          <DialogClose {...props}><Icon name="close" /></DialogClose>
        {/snippet}
      </Tip>
    </header>
    <Scroll>
      {#each shortcutsOf(show) as { shortcuts, title } (title)}
        <section>
          <h3 class="legend">{title}</h3>
          <dl>
            {#each shortcuts as { keys, label } (label)}
              <div>
                <dt>{label}</dt>
                <dd>
                  {#each keys.split(" ") as set (set)}
                    <kbd>{formatShortcut(set)}</kbd>
                  {/each}
                </dd>
              </div>
            {/each}
          </dl>
        </section>
      {/each}
    </Scroll>
  </DialogContent>
</Dialog>
