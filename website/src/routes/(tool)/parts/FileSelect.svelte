<script lang="ts">
import { Field, FieldLabel } from "@ui-sdk/svelte/field";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@ui-sdk/svelte/select";
import type { DeskFile } from "../desk/file.ts";
import Icon from "./Icon.svelte";

// For panels that work on one file; there is nothing to pick from one.
interface Props {
  files: readonly DeskFile[];
  onPick: (id: string) => void;
  /** The id of the file picked. */
  value: string;
}

const { files, onPick, value }: Props = $props();
const items = $derived(files.map(({ id, name }) => ({ label: name, value: id })));
</script>

{#if items.length > 1}
  <Field>
    <FieldLabel>File</FieldLabel>
    <Select
      {items}
      {value}
      onValueChange={(id) => {
        if (id !== null) {
          onPick(id);
        }
      }}
    >
      <SelectTrigger><SelectValue /><Icon name="chevron" /></SelectTrigger>
      <SelectContent>
        {#each items as item (item.value)}
          <SelectItem value={item.value}>{item.label}</SelectItem>
        {/each}
      </SelectContent>
    </Select>
  </Field>
{/if}
