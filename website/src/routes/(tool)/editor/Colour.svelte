<script lang="ts">
import { ColorPicker, ColorPickerInput, ColorPickerSwatches, ColorPickerSwatchItem } from "@ui-sdk/svelte/color-picker";
import { Field, FieldLabel } from "@ui-sdk/svelte/field";

interface Props {
  label: string;
  onChange: (color: string) => void;
  /** Like `#d92d20`; null for several. */
  value: string | null;
}

const PRESETS = ["#000000", "#ffffff", "#d92d20", "#f79009", "#ffd400", "#12b76a", "#1570ef", "#7a5af8"];

const { label, onChange, value }: Props = $props();
/** None for what the picker cannot read: it would still mark the preset it showed before. */
const unmarked = $derived(value?.startsWith("#") ? {} : { "aria-selected": false, "data-selected": undefined });
</script>

<Field>
  <FieldLabel>{label}</FieldLabel>
  <ColorPicker format="hex" value={value ?? ""} onValueChange={onChange}>
    <ColorPickerSwatches>
      {#each PRESETS as preset (preset)}
        <ColorPickerSwatchItem value={preset}>
          {#snippet render({ props })}
            <button type="button" {...props} {...unmarked}></button>
          {/snippet}
        </ColorPickerSwatchItem>
      {/each}
    </ColorPickerSwatches>
    <ColorPickerInput
      aria-label={`${label}, as a code`}
      placeholder={value === null ? "Mixed" : undefined}
      spellcheck={false}
    />
  </ColorPicker>
</Field>
