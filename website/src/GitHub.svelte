<script lang="ts">
import star from "@phosphor-icons/core/regular/star.svg?raw";
import { icon } from "./icon.ts";
import { stars } from "./stars.ts";

// The repository's star count; undefined shows none.
const { count }: { count: number | undefined } = $props();
const shown = $derived(count === undefined ? undefined : stars(count));
</script>

<a class="github" href="https://github.com/Martin-Carlsson/StarlightPDF" aria-label={shown?.label}>
  GitHub
  {#if shown}
    <span class="stars">
      {@html icon(star)}
      {shown.text}
    </span>
  {/if}
</a>
