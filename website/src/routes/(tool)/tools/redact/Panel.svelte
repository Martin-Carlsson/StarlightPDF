<script lang="ts">
import { announce } from "@ui-sdk/core";
import { Button } from "@ui-sdk/svelte/button";
import type { PdfInput } from "../../inputs.svelte.ts";
import { baseName, outcomeOf, type Size } from "../../library.ts";
import ActionKey from "../../parts/ActionKey.svelte";
import { focusNext } from "../../parts/focus.ts";
import Icon from "../../parts/Icon.svelte";
import InputPicker from "../../parts/InputPicker.svelte";
import Pager from "../../parts/Pager.svelte";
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
    <div class="stack">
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
      <Pager count={input.pages ?? 1} page={redaction.page} onTurn={(index) => redaction.turnTo(index)} />
    </div>
    <div class="stack">
      <h3 class="legend">Boxes</h3>
      {#if redaction.all.length + redaction.marks.length === 0}
        <p class="empty">None yet.</p>
      {:else}
        <ul class="entries">
          {#each redaction.marks as mark (mark.id)}
            <li class="entry">
              <span class="entry-text">
                <span class="entry-name">Page {mark.page + 1}, mark {mark.number}</span>
                <span class="entry-note">Already in file</span>
              </span>
              <span class="entry-keys">
                <Button
                  aria-label={`Show mark ${mark.number} on page ${mark.page + 1}`}
                  onclick={() => {
                    redaction.turnTo(mark.page);
                    announce(`Page ${mark.page + 1}, mark ${mark.number}`);
                  }}
                >
                  <Icon name="eye" />
                </Button>
              </span>
            </li>
          {/each}
          {#each redaction.all as placed (placed.id)}
            {const name = $derived(`box ${placed.number} on page ${placed.page + 1}`)}
            <li class="entry">
              <span class="entry-text">
                <span class="entry-name">Page {placed.page + 1}, box {placed.number}</span>
                <span class="entry-note">{placeOf(placed)}</span>
              </span>
              <span class="entry-keys">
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
              </span>
            </li>
          {/each}
        </ul>
      {/if}
      {#if redaction.lacking}
        <p class="hint">Some annotations cannot be read; any that are redaction marks may still be applied.</p>
      {/if}
      <p class="hint" id={hint}>
        Drag on the page to draw a box. On the keyboard, arrows move a box, Shift and arrows resize it, Delete removes
        it.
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
          task={async (job) => {
            // The input follows the file picker.
            const file = input;
            const blob = await redact(job, file, redaction.all);
            workspace.addResult(`${baseName(file.name)}-redacted.pdf`, blob, { password: file.password });
          }}
        />
      </div>
    </div>
  </div>
{/if}

<style>
.desk {
  display: grid;
  grid-template-columns: minmax(0, 1fr);
  gap: 1rem;
  width: 100%;

  @media (width >= 72rem) {
    grid-template-columns: minmax(0, max-content) 20rem;
    align-items: start;
  }

  /* The page is no wider than this. */
  & > .stack {
    grid-template-columns: minmax(0, 1fr);
  }

  /* Many boxes scroll, their keys' walls inside. */
  & .entries {
    max-height: 60dvh;
    margin: -0.25rem;
    padding: 0.25rem;
    overflow-y: auto;
  }
}
</style>
