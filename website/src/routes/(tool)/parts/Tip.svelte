<script lang="ts">
import { Button } from "@ui-sdk/svelte/button";
import { Tooltip, TooltipContent, TooltipTrigger } from "@ui-sdk/svelte/tooltip";
import type { Snippet } from "svelte";
import { steady } from "./steady.svelte.ts";

// A button with a tooltip: why it is disabled, else its label if that does not show.
interface Props {
  children?: Snippet;
  class?: string;
  /** Its accessible name. */
  label: string;
  onclick?: (event: MouseEvent) => void;
  /** Whether its label shows, so that no tooltip has to repeat it. */
  plain?: boolean;
  /** What is the button, if it opens something: gets the props to give that trigger. */
  trigger?: Snippet<[props: Record<string, unknown>]>;
  /** Why it is disabled; null if it is not. */
  why?: string | null;
}

const { children, class: name = "", label, onclick, plain = false, trigger, why = null }: Props = $props();
const idle = steady(() => plain && why === null);
const type = steady(() => (why === null ? "label" : "description"));
</script>

<Tooltip disabled={idle()} type={type()}>
  <TooltipTrigger aria-label={label}>
    {#snippet render({ props })}
      {#if trigger}
        {@render trigger(props)}
      {:else}
        <Button {...props} class={name} disabled={why !== null} focusableWhenDisabled {...onclick ? { onclick } : {}}>
          {@render children?.()}
        </Button>
      {/if}
    {/snippet}
  </TooltipTrigger>
  <TooltipContent>{why ?? label}</TooltipContent>
</Tooltip>
