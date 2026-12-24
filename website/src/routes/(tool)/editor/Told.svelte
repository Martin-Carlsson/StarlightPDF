<script lang="ts">
import { Button } from "@ui-sdk/svelte/button";
import { Tooltip, TooltipContent, TooltipTrigger } from "@ui-sdk/svelte/tooltip";
import type { Snippet } from "svelte";
import type { Attachment } from "svelte/attachments";
import Icon from "../parts/Icon.svelte";
import type { IconName } from "../parts/icons.ts";
import { steady } from "../parts/steady.svelte.ts";

// A button with a tooltip: why it is off, or what it does where only its icon says that.
interface Props {
  attach?: Attachment<HTMLElement>;
  /** Why it is off; null if it is not. */
  blocked?: string | null;
  /** Its text. */
  children?: Snippet;
  icon: IconName;
  /** Its name, if that is not its text. */
  label?: string;
  onclick: (event: MouseEvent) => void;
  primary?: boolean;
  /** Told while it is on. */
  tip?: string;
}

const { attach, blocked = null, children, icon, label, onclick, primary = false, tip }: Props = $props();
const told = $derived(blocked ?? tip);
const idle = steady(() => told === undefined);
const off = steady(() => blocked !== null);
const name = steady(() => (label === undefined ? {} : { "aria-label": label }));
</script>

<Tooltip disabled={idle()} type="description">
  <TooltipTrigger {...name()}>
    {#snippet render({ props })}
      <Button
        {...props}
        data-variant={primary ? "solid" : undefined}
        disabled={off()}
        focusableWhenDisabled
        {onclick}
        {@attach attach}
      >
        <Icon name={icon} />
        {@render children?.()}
      </Button>
    {/snippet}
  </TooltipTrigger>
  <TooltipContent>{told}</TooltipContent>
</Tooltip>
