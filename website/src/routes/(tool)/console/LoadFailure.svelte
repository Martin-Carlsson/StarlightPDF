<script lang="ts">
import { Button } from "@ui-sdk/svelte/button";
import { ready } from "./ready.svelte.ts";
</script>

<div class="empty-desk" role="alert">
  <p>{ready.failure}</p>
  <div class="actions">
    <Button data-variant="solid" disabled={ready.trying} focusableWhenDisabled onclick={async () => ready.again()}>
      Try again
    </Button>
  </div>
</div>
