<script lang="ts">
import { Button } from "@ui-sdk/svelte/button";
import type { Job } from "../job.svelte.ts";
import { workspace } from "../workspace.svelte.ts";
import Icon from "./Icon.svelte";
import type { IconName } from "./icons.ts";

interface Props {
  disabled?: boolean;
  icon?: IconName;
  label: string;
  /** Of two keys, the one people press most. */
  primary?: boolean;
  /** Run as a job: see `workspace.run`. */
  task: (job: Job) => Promise<void>;
}

const { disabled = false, icon, label, primary = false, task }: Props = $props();
</script>

<Button
  data-variant={primary ? "solid" : undefined}
  disabled={disabled || workspace.job !== null}
  focusableWhenDisabled
  onclick={() => {
    workspace.run(label, task);
  }}
>
  {#if icon}
    <Icon name={icon} />
  {/if}
  {label}
</Button>
