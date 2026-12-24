<script lang="ts">
import { MenuItem } from "@ui-sdk/svelte/menu";
import Icon from "./Icon.svelte";
import type { IconName } from "./icons.ts";

// An item of a menu; as menus have no tooltips, it says itself why it is disabled.
interface Props {
  icon: IconName;
  label: string;
  onSelect: () => void;
  shortcut?: string | undefined;
  /** Why it is disabled; null if it is not. */
  why?: string | null;
}

const { icon, label, onSelect, shortcut, why = null }: Props = $props();
</script>

<MenuItem
  aria-description={why}
  aria-label={label}
  disabled={why !== null}
  {onSelect}
  {...shortcut === undefined ? {} : { shortcut }}
>
  <Icon name={icon} />
  <span class="item-label">{label}</span>
  {#if why !== null}
    <span class="item-why">{why}</span>
  {/if}
</MenuItem>
