<script lang="ts">
import { Field, FieldLabel } from "@ui-sdk/svelte/field";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@ui-sdk/svelte/select";
import { workspace } from "../workspace.svelte.ts";
import Icon from "./Icon.svelte";

// Sets workspace.current, for tools that work on one PDF; there is nothing to pick from one.
const items = $derived(workspace.pdfs.map(({ id, name }) => ({ label: name, value: id })));
</script>

{#if items.length > 1}
  <Field>
    <FieldLabel>File</FieldLabel>
    <Select
      {items}
      value={workspace.current?.id ?? null}
      onValueChange={(id) => {
        workspace.current = workspace.pdfs.find((input) => input.id === id);
      }}
    >
      <SelectTrigger><SelectValue /><Icon name="chevron" /></SelectTrigger>
      <SelectContent>
        {#each items as { label, value } (value)}
          <SelectItem {value}>{label}</SelectItem>
        {/each}
      </SelectContent>
    </Select>
  </Field>
{/if}
