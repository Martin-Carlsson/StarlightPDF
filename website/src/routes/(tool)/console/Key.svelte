<script lang="ts">
import { ToolbarButton } from "@ui-sdk/svelte/toolbar";
import { Tooltip, TooltipContent, TooltipShortcut, TooltipTrigger } from "@ui-sdk/svelte/tooltip";
import type { Snippet } from "svelte";
import Icon from "../parts/Icon.svelte";
import { shownKeys } from "../parts/keys.ts";
import { steady } from "../parts/steady.svelte.ts";
import type { Action } from "./actions.ts";

interface Props extends Pick<Action, "icon" | "label" | "longest" | "shortcut"> {
  /** Why it is disabled; null if it is not. */
  blocked?: string | null;
  /** Shown in place of its label, which the key says already. */
  hint?: string | undefined;
  /** Shown under its icon; part of its label. */
  legend?: string;
  onclick?: (event: MouseEvent) => void;
  /** Whether it is on, if it is a key that stays so. */
  pressed?: boolean;
  primary?: boolean;
  /** What the key is, if it opens something: gets the props to give that trigger. */
  trigger?: Snippet<[props: Record<string, unknown>, face: Snippet]>;
}

const {
  blocked = null,
  hint,
  icon,
  label,
  legend,
  longest,
  onclick,
  pressed,
  primary = false,
  shortcut,
  trigger,
}: Props = $props();
const disabled = $derived(blocked !== null);
const told = $derived(blocked ?? hint);
const keys = $derived(shownKeys(shortcut));
const type = steady(() => (told === undefined ? "label" : "description"));
</script>

{#snippet face()}
  <Icon name={icon} />
  {#if legend !== undefined}
    <span class="key-legend" data-longest={longest}>{legend}</span>
  {/if}
{/snippet}

<Tooltip type={type()} {...keys === undefined ? {} : { shortcut: keys }}>
  <TooltipTrigger aria-label={label}>
    {#snippet render({ props })}
      {#if trigger}
        <ToolbarButton {...props} class="key" data-why={blocked} {disabled}>
          {#snippet render({ props: joined })}
            {@render trigger(joined, face)}
          {/snippet}
        </ToolbarButton>
      {:else}
        <ToolbarButton
          {...props}
          class="key"
          aria-pressed={pressed}
          data-why={blocked}
          data-variant={primary || pressed ? "solid" : undefined}
          {disabled}
          {...onclick ? { onclick } : {}}
        >
          {@render face()}
        </ToolbarButton>
      {/if}
    {/snippet}
  </TooltipTrigger>
  <TooltipContent>
    {told ?? label}
    {#if !disabled}
      <TooltipShortcut />
    {/if}
  </TooltipContent>
</Tooltip>
