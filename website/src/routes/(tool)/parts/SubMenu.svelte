<script lang="ts">
import { MenuSub, MenuSubContent, MenuSubTrigger } from "@ui-sdk/svelte/menu";
import type { Snippet } from "svelte";
import Icon from "./Icon.svelte";
import type { IconName } from "./icons.ts";

// An item of a menu that opens another, whose items are inside.
interface Props {
  children: Snippet;
  icon: IconName;
  label: string;
  /** Why it is disabled; null if it is not. */
  why?: string | null;
}

const { children, icon, label, why = null }: Props = $props();
</script>

<MenuSub>
  <MenuSubTrigger aria-description={why} aria-label={label} disabled={why !== null}>
    <Icon name={icon} />
    <span class="item-label">{label}</span>
    {#if why === null}
      <Icon name="later" />
    {:else}
      <span class="item-why">{why}</span>
    {/if}
  </MenuSubTrigger>
  <MenuSubContent>{@render children()}</MenuSubContent>
</MenuSub>
