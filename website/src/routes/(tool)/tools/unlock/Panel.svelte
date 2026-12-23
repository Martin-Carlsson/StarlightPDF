<script lang="ts">
import InputPages from "../../parts/InputPages.svelte";
import { workspace } from "../../workspace.svelte.ts";
import Remover from "./Remover.svelte";

const input = $derived(workspace.current);
</script>

<InputPages />
{#if input}
  <!-- Made anew, so a password typed for one file is not offered to another. -->
  {#key input}
    <Remover {input} />
  {/key}
{/if}
