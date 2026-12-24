<script lang="ts">
import { Toggle } from "@ui-sdk/svelte/toggle";
import { Tooltip, TooltipContent, TooltipTrigger } from "@ui-sdk/svelte/tooltip";
import { icon } from "../../../icon.ts";
import { type Sense, turn } from "./feel.ts";

// A key that switches a sense. Its name stays: `aria-pressed` says whether it is on.

interface Props {
  class?: string;
  /** Its icon while it is off, and while on: markup. */
  icons: readonly [off: string, on: string];
  label: string;
  on: boolean;
  sense: Sense;
  /** What it is now, and what a press does. */
  told: string;
}

const { class: className, icons, label, on, sense, told }: Props = $props();
</script>

<Tooltip type="description">
  <TooltipTrigger aria-label={label}>
    {#snippet render({ props })}
      <Toggle
        {...props}
        class={className}
        data-slot="toggle"
        data-switches={sense}
        pressed={on}
        onPressedChange={(next: boolean) => turn(sense, next)}
      >
        {@html icon(icons[on ? 1 : 0])}
      </Toggle>
    {/snippet}
  </TooltipTrigger>
  <TooltipContent>{told}</TooltipContent>
</Tooltip>
