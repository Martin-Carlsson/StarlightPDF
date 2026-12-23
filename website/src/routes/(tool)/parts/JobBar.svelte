<script lang="ts">
import { Button } from "@ui-sdk/svelte/button";
import { Progress, ProgressIndicator, ProgressLabel, ProgressTrack, ProgressValue } from "@ui-sdk/svelte/progress";
import { workspace } from "../workspace.svelte.ts";
</script>

{#if workspace.job}
  <div class="job">
    <Progress value={workspace.job.progress} max={1} format={{ style: "percent" }}>
      <ProgressLabel>{workspace.job.label}</ProgressLabel>
      <ProgressValue />
      <ProgressTrack><ProgressIndicator /></ProgressTrack>
    </Progress>
    <Button onclick={() => workspace.job?.cancel()}>Cancel</Button>
  </div>
{/if}
