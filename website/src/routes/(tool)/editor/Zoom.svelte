<script lang="ts">
import { NumberInput, NumberInputControl } from "@ui-sdk/svelte/number-input";
import { ToolbarInput } from "@ui-sdk/svelte/toolbar";
import { Tooltip, TooltipContent, TooltipTrigger } from "@ui-sdk/svelte/tooltip";
import type { Zoom } from "./board.ts";

interface Props {
  onZoom: (zoom: number) => void;
  zoom: Zoom;
}

const { onZoom, zoom }: Props = $props();
const [least, most] = $derived([Math.floor(zoom.range[0] * 100) / 100, Math.floor(zoom.range[1] * 100) / 100]);
</script>

<NumberInput
  class="editor-zoom"
  format={{ maximumFractionDigits: 0, style: "percent", useGrouping: false }}
  largeStep={0.25}
  max={most}
  min={least}
  onValueCommit={(value: number | null) => {
    if (value !== null) {
      onZoom(value >= most ? zoom.range[1] : value);
    }
  }}
  step={0.01}
  value={Math.round(zoom.zoom * 100) / 100}
>
  <Tooltip type="description">
    <TooltipTrigger aria-label="Zoom">
      {#snippet render({ props })}
        <ToolbarInput {...props} ondblclick={() => onZoom(1)}>
          {#snippet render({ props: joined })}
            <NumberInputControl {...joined} />
          {/snippet}
        </ToolbarInput>
      {/snippet}
    </TooltipTrigger>
    <TooltipContent>Type a zoom, or double-click for 100%</TooltipContent>
  </Tooltip>
</NumberInput>
