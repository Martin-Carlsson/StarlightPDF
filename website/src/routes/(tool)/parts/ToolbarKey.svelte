<script lang="ts">
import { ToolbarButton } from "@ui-sdk/svelte/toolbar";
import { Tooltip, TooltipContent, TooltipTrigger } from "@ui-sdk/svelte/tooltip";
import Icon from "./Icon.svelte";
import type { IconName } from "./icons.ts";

interface Props {
  disabled?: boolean;
  icon: IconName;
  label: string;
  onclick: () => void;
}

const { disabled = false, icon, label, onclick }: Props = $props();
</script>

<Tooltip type="label">
  <TooltipTrigger aria-label={label}>
    {#snippet render({ props })}
      <ToolbarButton {...props} {disabled} {onclick}><Icon name={icon} /></ToolbarButton>
    {/snippet}
  </TooltipTrigger>
  <TooltipContent side="bottom">{label}</TooltipContent>
</Tooltip>
