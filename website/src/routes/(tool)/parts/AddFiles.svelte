<script lang="ts">
import { FileInputTrigger } from "@ui-sdk/svelte/file-input";
import Icon from "./Icon.svelte";
import { picker } from "./picker.ts";

const { primary = false }: { primary?: boolean } = $props();
</script>

<FileInputTrigger controller={picker} data-variant={primary ? "solid" : undefined}>
  <Icon name="add" />
  Add files
</FileInputTrigger>
