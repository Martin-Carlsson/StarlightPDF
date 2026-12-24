<script lang="ts">
import Icon from "../parts/Icon.svelte";
import PageImage from "../parts/PageImage.svelte";
import { desk } from "./desk.svelte.ts";
import { type DeskFile, labelOf, type PageRef, sizeOf } from "./file.ts";
import { counted } from "./names.ts";
import { marginOf } from "./place.ts";
import { StripsPage } from "./strips.ts";

interface Props {
  file: DeskFile;
  index: number;
  page: PageRef;
}

const { file, index, page }: Props = $props();
const size = $derived(sizeOf(page));
const mark = $derived(desk.marks.get(page.id));
const found = $derived(desk.found.get(page.id));
const matches = $derived(found === undefined ? null : counted(found, "match", "matches"));
const leftOut = $derived(desk.leftOut.has(page.id));
const why = $derived(desk.shut.get(page.source.id));
const label = $derived(
  [
    labelOf(file, page, index),
    ...(why === undefined ? [] : [why === "password" ? "locked" : "not readable"]),
    ...(mark === undefined ? [] : [mark]),
    ...(matches === null ? [] : [matches]),
    ...(leftOut ? ["left out"] : []),
  ].join(", "),
);
</script>

<StripsPage
  class="page"
  aria-label={label}
  data-cut={mark === undefined ? undefined : ""}
  data-found={matches === null ? undefined : ""}
  data-left-out={leftOut ? "" : undefined}
  data-kind={page.source.kind}
  data-shut={why}
  file={file.id}
  {index}
  value={page.id}
>
  {#if mark !== undefined}
    <span class="cut-mark">{mark}</span>
  {:else if leftOut}
    <span class="cut-mark">Left out</span>
  {:else if matches !== null}
    <span class="cut-mark">{matches}</span>
  {/if}
  <span class="page-frame">
    <span
      class="paper"
      style:--ratio={size.width / size.height}
      style:--margin={page.source.kind === "image" ? marginOf(page.paper) : 0}
    >
      {#if why !== undefined}
        <Icon name={why === "password" ? "lock" : "warning"} />
      {:else}
        <PageImage {page} />
      {/if}
    </span>
  </span>
  <span class="page-number">{index + 1}</span>
</StripsPage>
