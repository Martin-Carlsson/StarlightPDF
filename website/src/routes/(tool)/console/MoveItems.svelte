<script lang="ts">
import { MenuSeparator } from "@ui-sdk/svelte/menu";
import { desk } from "../desk/desk.svelte.ts";
import MenuAction from "../parts/MenuAction.svelte";

// The items of a menu that move the selected pages, within their files or to another.
/** Runs before they are moved. */
const { onMove }: { onMove?: () => void } = $props();

function move(act: () => void): void {
  onMove?.();
  act();
}
</script>

<MenuAction
  icon="previous"
  label="One place earlier"
  onSelect={() => move(() => desk.shift(-1))}
  why={desk.canShift(-1) ? null : "Already first"}
/>
<MenuAction
  icon="later"
  label="One place later"
  onSelect={() => move(() => desk.shift(1))}
  why={desk.canShift(1) ? null : "Already last"}
/>
<MenuSeparator />
{#each desk.open as { id, name } (id)}
  <MenuAction
    icon="move"
    label={`End of ${name}`}
    onSelect={() => move(() => desk.moveTo({ before: null, file: id }))}
  />
{/each}
<MenuAction icon="blank" label="New file" onSelect={() => move(() => desk.moveTo(null))} />
