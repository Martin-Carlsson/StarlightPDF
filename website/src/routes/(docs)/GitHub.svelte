<script lang="ts">
import { stars } from "../../stars.ts";

// The repository's star count; undefined shows none.
const { count }: { count: number | undefined } = $props();
const shown = $derived(count === undefined ? undefined : stars(count));
</script>

<a class="github" href="https://github.com/Martin-Carlsson/StarlightPDF" aria-label={shown?.label}>
  GitHub
  {#if shown}
    <span class="stars">
      <svg viewBox="0 0 16 16" aria-hidden="true">
        <path d="M8 1.5l1.9 4.1 4.4.5-3.3 3 .9 4.4L8 11.3l-3.9 2.2.9-4.4-3.3-3 4.4-.5Z" />
      </svg>
      {shown.text}
    </span>
  {/if}
</a>
