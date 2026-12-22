<script lang="ts">
import {
  Command,
  type CommandData,
  type CommandDataItem,
  CommandEmpty,
  CommandInput,
  CommandItem,
  CommandList,
} from "@ui-sdk/svelte/command";
import {
  Dialog,
  DialogBackdrop,
  DialogContent,
  DialogShortcut,
  DialogTitle,
  DialogTrigger,
} from "@ui-sdk/svelte/dialog";
import { goto } from "$app/navigation";
import type { SearchEntry } from "./types.ts";

interface Result extends CommandDataItem {
  page: string | null;
}

const FIELD = /^(?:input|select|textarea)$/iu;
let open = $state(false);
let status: "idle" | "loading" | "error" = $state("idle");
let entries: SearchEntry[] | null = $state(null);

const loaded: readonly SearchEntry[] = $derived(entries ?? []);
const pages: Result[] = $derived(loaded.map(({ href, title }) => ({ label: title, page: null, value: href })));
const items: Result[] = $derived([
  ...pages,
  ...loaded.flatMap(({ headings, href, title }) =>
    headings.map(({ id, text }) => ({ label: text, page: title, value: `${href}#${id}` })),
  ),
]);
const pageOf = $derived(new Map(items.map(({ page, value }) => [value, page])));

function load(): void {
  if (entries !== null || status === "loading") {
    return;
  }
  status = "loading";
  fetch("/docs/search.json")
    .then((response) => response.json() as Promise<SearchEntry[]>)
    .then(
      (found) => {
        entries = found;
        status = "idle";
      },
      () => {
        status = "error";
      },
    );
}

function typing(target: EventTarget | null): boolean {
  return target instanceof HTMLElement && (target.isContentEditable || FIELD.test(target.tagName));
}

function slash(event: KeyboardEvent): void {
  const modified = event.ctrlKey || event.metaKey || event.altKey;
  if (event.key === "/" && !modified && !open && !event.defaultPrevented && !typing(event.target)) {
    event.preventDefault();
    open = true;
    load();
  }
}

async function run(value: string): Promise<void> {
  open = false;
  await goto(value);
}

function results(data: CommandData): CommandDataItem[] {
  return data.filter((entry): entry is CommandDataItem => typeof entry !== "string" && !("type" in entry));
}
</script>

<svelte:window onkeydown={slash} />

<Dialog
  bind:open
  onOpenChange={(next) => {
    if (next) {
      load();
    }
  }}
>
  <DialogTrigger class="search-trigger" shortcut="mod+k">
    <span>Search documentation…</span>
    <DialogShortcut />
  </DialogTrigger>
  <DialogBackdrop class="backdrop" />
  <DialogContent class="search">
    <DialogTitle class="sr-only">Search documentation</DialogTitle>
    <Command {items} emptyItems={pages} {status} filter="contains" autoHighlight onAction={run}>
      <CommandInput aria-label="Search documentation" placeholder="Search documentation…" />
      <CommandEmpty>
        {#snippet children(state)}
          {#if status === "error"}
            Search is unavailable.
          {:else if state.loading}
            Loading…
          {:else}
            No results found.
          {/if}
        {/snippet}
      </CommandEmpty>
      <CommandList>
        {#snippet children(state)}
          {#each results(state.items) as result (result.value)}
            {const page = $derived(pageOf.get(result.value))}
            <CommandItem value={result.value} label={result.label}>
              <span>{result.label}</span>
              {#if page}
                <span class="result-page">{page}</span>
              {/if}
            </CommandItem>
          {/each}
        {/snippet}
      </CommandList>
    </Command>
  </DialogContent>
</Dialog>
