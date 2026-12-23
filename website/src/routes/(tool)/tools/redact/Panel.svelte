<script lang="ts">
import { announce } from "@ui-sdk/core";
import { Button } from "@ui-sdk/svelte/button";
import {
  Pagination,
  PaginationEllipsis,
  PaginationItem,
  PaginationLink,
  PaginationList,
  PaginationNext,
  PaginationPrevious,
} from "@ui-sdk/svelte/pagination";
import type { PdfInput } from "../../inputs.svelte.ts";
import { baseName, outcomeOf, type Size } from "../../library.ts";
import ActionKey from "../../parts/ActionKey.svelte";
import { focusNext } from "../../parts/focus.ts";
import Icon from "../../parts/Icon.svelte";
import InputPicker from "../../parts/InputPicker.svelte";
import { workspace } from "../../workspace.svelte.ts";
import Board from "./Board.svelte";
import { readSheet, redact, type Sheet } from "./pdf.ts";
import { type Placed, Redaction } from "./redaction.svelte.ts";

/** Of a box added by key, in points. */
const ADDED: Size = { height: 24, width: 120 };

const hint = $props.id();
const redactions = new WeakMap<PdfInput, Redaction>();
let addKey: HTMLElement | undefined;

const input = $derived(workspace.current);
const redaction = $derived(input && redactionOf(input));
const sheet = $derived(input && redaction && !input.locked ? readSheet(input, redaction.page) : undefined);

$effect(() => {
  if (input && redaction && !input.locked) {
    redaction.read(input);
  }
});

/** The boxes of `pdf`, which outlast a change of file. */
function redactionOf(pdf: PdfInput): Redaction {
  const found = redactions.get(pdf) ?? new Redaction();
  redactions.set(pdf, found);
  return found;
}

/** Adds a box to the middle of the page shown now, though another may be once its size is read. */
async function add(boxes: Redaction, read: Promise<Sheet>): Promise<void> {
  const { page } = boxes;
  const outcome = await outcomeOf(read);
  if ("why" in outcome) {
    return;
  }
  const { size } = outcome.value;
  const width = Math.min(ADDED.width, size.width);
  const height = Math.min(ADDED.height, size.height);
  boxes.add(page, {
    height,
    width,
    x: Math.round((size.width - width) / 2),
    y: Math.round((size.height - height) / 2),
  });
}

function focusAdd(): void {
  addKey?.focus();
}

/** Removes a box of the page shown and focuses the one before it. */
function removeShown(boxes: Redaction, id: string): void {
  const ids = Object.keys(boxes.shown);
  const next = ids[ids.indexOf(id) - 1] ?? ids[1];
  if (next === undefined) {
    focusAdd();
  } else {
    boxes.wanted = next;
  }
  boxes.remove(id);
}

function placeOf({ box }: Placed): string {
  const [x, y, width, height] = [box.x, box.y, box.width, box.height].map(Math.round);
  return `${x}, ${y} · ${width} × ${height} pt`;
}
</script>

<InputPicker />
{#if input && redaction}
  <div class="desk">
    <div class="well">
      {#if sheet}
        {#key sheet}
          <svelte:boundary>
            {const shown = $derived(await outcomeOf(sheet))}
            {#if "why" in shown}
              <p class="empty">Cannot show the page: {shown.why}</p>
            {:else}
              <Board describedby={hint} onremove={(id) => removeShown(redaction, id)} {redaction} sheet={shown.value} />
            {/if}
            {#snippet pending()}
              <p class="empty">Loading</p>
            {/snippet}
          </svelte:boundary>
        {/key}
      {:else}
        <Button onclick={async () => workspace.unlock(input)}><Icon name="unlock" /> Unlock</Button>
      {/if}
    </div>
    <div class="stack">
      <h3 class="legend">Boxes</h3>
      {#if redaction.all.length + redaction.marks.length === 0}
        <p class="empty">None yet.</p>
      {:else}
        <ul class="chips">
          {#each redaction.marks as mark (mark.id)}
            <li class="chip">
              <span class="chip-name">Page {mark.page + 1}, mark {mark.number}</span>
              <span class="chip-note">Already in file</span>
              <Button
                aria-label={`Show mark ${mark.number} on page ${mark.page + 1}`}
                onclick={() => {
                  redaction.turnTo(mark.page);
                  announce(`Page ${mark.page + 1}, mark ${mark.number}`);
                }}
              >
                <Icon name="eye" />
              </Button>
            </li>
          {/each}
          {#each redaction.all as placed (placed.id)}
            {const name = $derived(`box ${placed.number} on page ${placed.page + 1}`)}
            <li class="chip">
              <span class="chip-name">Page {placed.page + 1}, box {placed.number}</span>
              <span class="chip-note">{placeOf(placed)}</span>
              <Button aria-label={`Show ${name}`} onclick={() => redaction.show(placed)}><Icon name="eye" /></Button>
              <Button
                aria-label={`Remove ${name}`}
                onclick={(event) => {
                  focusNext(event.currentTarget as HTMLElement, focusAdd);
                  redaction.remove(placed.id);
                }}
              >
                <Icon name="close" />
              </Button>
            </li>
          {/each}
        </ul>
      {/if}
      {#if redaction.lacking}
        <p class="hint">Some annotations cannot be read; any that are redaction marks may still be applied.</p>
      {/if}
    </div>
  </div>
  <Pagination
    aria-label="Pages"
    pageCount={input.pages ?? 1}
    page={redaction.page + 1}
    onPageChange={(page) => redaction.turnTo(page - 1)}
  >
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
  <p class="hint" id={hint}>
    Drag on the page to draw a box. On the keyboard, arrows move a box, Shift and arrows resize it, Delete removes it.
  </p>
  <div class="actions">
    <Button
      disabled={!sheet}
      focusableWhenDisabled
      onclick={async () => {
        if (sheet) {
          await add(redaction, sheet);
        }
      }}
      {@attach (key: HTMLElement) => {
        addKey = key;
      }}
    >
      <Icon name="add" />
      Add box
    </Button>
    <Button disabled={redaction.all.length === 0} focusableWhenDisabled onclick={() => redaction.clear()}>
      <Icon name="delete" />
      Clear all
    </Button>
    <ActionKey
      icon="redact"
      label="Apply"
      primary
      disabled={redaction.all.length + redaction.marks.length === 0 && !redaction.lacking}
      task={async (job) =>
        workspace.addResult(`${baseName(input.name)}-redacted.pdf`, await redact(job, input, redaction.all))}
    />
  </div>
{/if}

<style>
.desk {
  display: grid;
  gap: 1rem;
  width: 100%;

  @media (width >= 64rem) {
    grid-template-columns: minmax(0, 1fr) 15rem;
    align-items: start;
  }

  /* Many boxes scroll, their keys' walls and shadows inside. */
  & .chips {
    max-height: 60dvh;
    padding: 0.125rem 0.125rem 0.5rem;
    overflow-y: auto;
  }
}
</style>
