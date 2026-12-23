<script lang="ts">
import { ICONS, type IconName } from "./icons.ts";

interface Props {
  name: IconName;
}

const { name }: Props = $props();
</script>

<svg class="icon" viewBox="0 0 16 16" aria-hidden="true"><path d={ICONS[name]} /></svg>
