<script lang="ts">
import { Field, FieldLabel } from "@ui-sdk/svelte/field";
import { Slider, SliderControl, SliderIndicator, SliderThumb, SliderTrack, SliderValue } from "@ui-sdk/svelte/slider";

interface Props {
  label: string;
  /** 1 to 100. */
  value: number;
}

let { label, value = $bindable() }: Props = $props();
</script>

<Field>
  <Slider min={1} thumbAlignment="edge" bind:value>
    <div class="heading">
      <FieldLabel>{label}</FieldLabel>
      <SliderValue />
    </div>
    <SliderControl>
      <SliderTrack>
        <SliderIndicator />
        <SliderThumb />
      </SliderTrack>
    </SliderControl>
  </Slider>
</Field>

<style>
.heading {
  display: flex;
  justify-content: space-between;
}
</style>
