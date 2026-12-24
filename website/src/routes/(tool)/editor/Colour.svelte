<script lang="ts">
import { ColorPicker, ColorPickerInput, ColorPickerSwatches, ColorPickerSwatchItem } from "@ui-sdk/svelte/color-picker";
import { Field, FieldLabel } from "@ui-sdk/svelte/field";

interface Props {
  label: string;
  onChange: (color: string) => void;
  /** Like `#d92d20`. */
  value: string;
}

const PRESETS = ["#000000", "#ffffff", "#d92d20", "#f79009", "#ffd400", "#12b76a", "#1570ef", "#7a5af8"];

const { label, onChange, value }: Props = $props();
</script>

<Field>
  <FieldLabel>{label}</FieldLabel>
  <ColorPicker format="hex" {value} onValueChange={onChange}>
    <ColorPickerSwatches>
      {#each PRESETS as preset (preset)}
        <ColorPickerSwatchItem value={preset} />
      {/each}
    </ColorPickerSwatches>
    <ColorPickerInput aria-label={`${label}, as a code`} spellcheck={false} />
  </ColorPicker>
</Field>
