<script lang="ts">
import { Field, FieldError, FieldLabel } from "@ui-sdk/svelte/field";
import { NumberInput, NumberInputControl } from "@ui-sdk/svelte/number-input";
import { Slider, SliderControl, SliderIndicator, SliderThumb, SliderTrack } from "@ui-sdk/svelte/slider";
import { placeOf, problemOf, STOPS } from "./resolution.ts";
import { keepTyped } from "./whole.ts";

/** In pixels per inch; null while empty, and maybe one that `problemOf` refuses. */
let { value = $bindable() }: { value: number | null } = $props();

const problem = $derived(problemOf(value));
/** The thumb says what the field has, also between two stops. */
const spoken = $derived.by(() => {
  const text = value === null ? "Empty" : `${value} DPI`;
  return () => text;
});
</script>

<div class="resolution">
  <Field invalid={problem !== undefined}>
    <div class="heading">
      <FieldLabel>Resolution (DPI)</FieldLabel>
      <!-- Without bounds, which it would silently enforce. -->
      <NumberInput bind:value onValueChange={keepTyped}><NumberInputControl /></NumberInput>
    </div>
    <FieldError>{problem}</FieldError>
  </Field>
  <Slider
    format={spoken}
    largeStep={1}
    max={STOPS.length - 1}
    thumbAlignment="edge"
    bind:value={
      () => placeOf(value),
      (place) => {
        value = STOPS[place] ?? value;
      }
    }
  >
    <SliderControl>
      <SliderTrack>
        <SliderIndicator />
        <SliderThumb aria-label="Resolution" />
      </SliderTrack>
      <div class="stops" aria-hidden="true">
        {#each STOPS as stop (stop)}
          <span>{stop}</span>
        {/each}
      </div>
    </SliderControl>
  </Slider>
</div>

<style>
.heading {
  display: flex;
  gap: 1rem;
  align-items: center;
  justify-content: space-between;
}

.resolution {
  display: grid;
  gap: 0.25rem;

  & :global([data-slot="number-input-control"]) {
    width: 4.5rem;
    margin-inline-end: 0;
  }

  /* The stops are in the control, so that a press on one goes there. */
  & :global([data-slot="slider-control"]) {
    display: grid;
    gap: 0.625rem;
    height: auto;
    padding-block: 0.4375rem;
  }
}

/* Each centered under where the thumb, inside the track at its ends, stops. */
.stops {
  display: flex;
  justify-content: space-between;
  padding-inline: 0.625rem;
  font-size: 0.75rem;
  font-variant-numeric: tabular-nums;

  & span {
    display: flex;
    justify-content: center;
    width: 0;
  }
}
</style>
