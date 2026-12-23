<script lang="ts">
import { workspace } from "../workspace.svelte.ts";
import InputPicker from "./InputPicker.svelte";
import PageStrip from "./PageStrip.svelte";

// The file that tools working on one PDF take, and its pages.
interface Props {
  /** As in PageStrip. */
  picked?: ReadonlySet<number> | undefined;
  /** As in PageStrip. */
  starts?: ReadonlyMap<number, string> | undefined;
}

const { picked, starts }: Props = $props();
const file = $derived(workspace.current);
</script>

<InputPicker />
{#if file}
  {#key file}
    <PageStrip {file} {picked} {starts} />
  {/key}
{/if}
