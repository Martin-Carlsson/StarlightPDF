<script lang="ts">
import { Checkbox, CheckboxGroup, CheckboxIndicator } from "@ui-sdk/svelte/checkbox";
import { formatFileSize } from "@ui-sdk/svelte/file-input";
import { Label } from "@ui-sdk/svelte/label";
import { SegmentedControl, SegmentedControlIndicator, SegmentedControlItem } from "@ui-sdk/svelte/segmented-control";
import { Switch, SwitchThumb } from "@ui-sdk/svelte/switch";
import { desk } from "../../desk/desk.svelte.ts";
import { bytesOf, type DeskFile } from "../../desk/file.ts";
import { counted } from "../../desk/names.ts";
import Icon from "../../parts/Icon.svelte";
import LossNote from "../../parts/LossNote.svelte";
import ResolutionField from "../../parts/ResolutionField.svelte";
import SliderField from "../../parts/SliderField.svelte";
import { changeText, namesOf, noted } from "../../parts/text.ts";
import type { PanelProps } from "../../tools.ts";
import PanelForm from "../PanelForm.svelte";
import { compress } from "./compress.ts";
import { isWrong, OPTIMIZATIONS, optionsOf, PRESETS, type PresetId } from "./options.ts";
import { run, settings } from "./settings.svelte.ts";

const LISTED = 3;
const IDS = Object.keys(PRESETS) as PresetId[];

const { close: _ }: PanelProps = $props();

const blocked = $derived.by(() => {
  if (desk.targets.length === 0) {
    return "No files to compress";
  }
  return isWrong(settings) ? "Correct the resolution first" : null;
});

/** The sizes of `files` before and after, each if they are few. */
function sizesOf(files: readonly DeskFile[]): string[] {
  const sizes = files.map((file) => ({ after: bytesOf(file) ?? 0, before: file.before ?? 0, name: file.name }));
  const listed = sizes.length > LISTED ? [] : sizes;
  const all = {
    after: sizes.reduce((sum, { after }) => sum + after, 0),
    before: sizes.reduce((sum, { before }) => sum + before, 0),
    name: `All ${sizes.length} files`,
  };
  return [...listed, ...(sizes.length > 1 ? [all] : [])].map(
    ({ after, before, name }) => `${name}: ${changeText(formatFileSize(before), formatFileSize(after))}`,
  );
}

async function apply(): Promise<void> {
  const { targets } = desk;
  const options = optionsOf(settings);
  await run.start(
    "Compressing",
    async (job) => compress(job, targets, options),
    ({ failed, left, made }) => {
      const names = left.length === 0 ? "" : `not smaller: ${namesOf(left)}`;
      if (made.size > 0) {
        desk.swap(
          new Map([...made].map(([file, one]) => [file, [one]])),
          `${noted(`Compressed ${counted(made.size, "file")}`, [...made.keys()])}${names && `, ${names}`}`,
        );
      } else if (names !== "") {
        desk.note = `Left alone, ${names}`;
      }
      return { done: sizesOf([...made.values()]), failed, left: names && `Left alone, ${names}.` };
    },
  );
}
</script>

<PanelForm action="Compress now" {blocked} changes={desk.targets} onApply={apply} {run}>
  <SegmentedControl
    aria-label="How much"
    aria-describedby="compress-about"
    value={settings.preset}
    onValueChange={(value) => {
      settings.preset = IDS.find((id) => id === value) ?? "balanced";
    }}
  >
    <SegmentedControlIndicator />
    {#each IDS as id (id)}
      <SegmentedControlItem value={id}>{PRESETS[id].label}</SegmentedControlItem>
    {/each}
  </SegmentedControl>
  <p class="hint" id="compress-about">{PRESETS[settings.preset].about}</p>
  {#if settings.preset === "custom"}
    <Label>
      <Switch bind:checked={settings.recompress}><SwitchThumb /></Switch>
      Recompress images
    </Label>
    {#if settings.recompress}
      <SliderField label="Image quality" bind:value={settings.quality} />
    {/if}
    <Label>
      <Switch bind:checked={settings.downsample}><SwitchThumb /></Switch>
      Reduce image resolution
    </Label>
    {#if settings.downsample}
      <ResolutionField bind:value={settings.resolution} />
    {/if}
    <CheckboxGroup
      class="stack"
      aria-label="Without a change to how it looks"
      value={[...settings.chosen]}
      onValueChange={(chosen) => {
        settings.chosen = chosen;
      }}
    >
      {#each OPTIMIZATIONS as { label, value } (value)}
        <Label>
          <Checkbox {value}>
            <CheckboxIndicator><Icon name="check" /></CheckboxIndicator>
          </Checkbox>
          {label}
        </Label>
      {/each}
    </CheckboxGroup>
  {/if}
  <Label>
    <Switch bind:checked={settings.grayscale}><SwitchThumb /></Switch>
    Greyscale
  </Label>
  <LossNote files={desk.targets} />
</PanelForm>
