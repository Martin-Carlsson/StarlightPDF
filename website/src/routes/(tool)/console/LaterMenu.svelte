<script lang="ts">
import { Menu, MenuContent, MenuItem } from "@ui-sdk/svelte/menu";
import { createTooltipController, Tooltip, TooltipContent, TooltipTrigger } from "@ui-sdk/svelte/tooltip";
import type { Snippet } from "svelte";
import Icon from "../parts/Icon.svelte";
import { PLANNED } from "../tools.ts";

// The tools the library cannot do yet. Its trigger is inside.
const { children }: { children: Snippet } = $props();
const tooltip = createTooltipController();
</script>

<Menu presentation="auto">
  {@render children()}
  <MenuContent class="later-menu" align="end">
    {#each PLANNED as { icon, id, label } (id)}
      <TooltipTrigger controller={tooltip}>
        {#snippet render({ props })}
          <MenuItem {...props} value={id} disabled>
            <Icon name={icon} />
            {label}
          </MenuItem>
        {/snippet}
      </TooltipTrigger>
    {/each}
  </MenuContent>
</Menu>
<Tooltip controller={tooltip}>
  <TooltipContent side="left">Not implemented yet</TooltipContent>
</Tooltip>
