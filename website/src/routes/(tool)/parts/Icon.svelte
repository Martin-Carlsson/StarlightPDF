<script lang="ts">
import { icon } from "../../../icon.ts";
import { ICONS, type IconName } from "./icons.ts";

interface Props {
  name: IconName;
}

const { name }: Props = $props();
</script>

{@html icon(ICONS[name])}
