<script lang="ts">
import {
  Pagination,
  PaginationEllipsis,
  PaginationItem,
  PaginationLink,
  PaginationList,
  PaginationNext,
  PaginationPrevious,
} from "@ui-sdk/svelte/pagination";
import Icon from "./Icon.svelte";

interface Props {
  count: number;
  onTurn: (index: number) => void;
  /** The index of the page shown. */
  page: number;
}

const { count, onTurn, page }: Props = $props();
</script>

<Pagination aria-label="Pages" pageCount={count} page={page + 1} onPageChange={(number) => onTurn(number - 1)}>
  <PaginationList>
    {#snippet children({ items })}
      <PaginationItem>
        <PaginationPrevious aria-label="Previous page"><Icon name="previous" /></PaginationPrevious>
      </PaginationItem>
      {#each items as item (item)}
        <PaginationItem>
          {#if typeof item === "number"}
            <PaginationLink page={item} aria-label={`Page ${item}`} />
          {:else}
            <PaginationEllipsis />
          {/if}
        </PaginationItem>
      {/each}
      <PaginationItem>
        <PaginationNext aria-label="Next page"><Icon name="later" /></PaginationNext>
      </PaginationItem>
    {/snippet}
  </PaginationList>
</Pagination>
