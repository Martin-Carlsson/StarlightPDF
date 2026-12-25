<script lang="ts">
import { Button } from "@ui-sdk/svelte/button";
import { Field, FieldDescription, FieldError, FieldLabel } from "@ui-sdk/svelte/field";
import { Textarea } from "@ui-sdk/svelte/textarea";
import { counted } from "../desk/names.ts";
import { lowered } from "../parts/annotations.ts";
import { steady } from "../parts/steady.svelte.ts";
import { asking } from "./asking.ts";
import { type HeldNote, rowOf, type Session } from "./session.svelte.ts";
import Told from "./Told.svelte";

// The annotations that the page shown has already.
interface Props {
  /** Why nothing can change now; null if it can. */
  busy: string | null;
  onAsk: (note: HeldNote) => void;
  session: Session;
}

/** Of a link. */
const GONE = "Its page is not in the file";

const { busy, onAsk, session }: Props = $props();
const notes = $derived(session.notesHere.filter(({ change }) => change !== null));
const chosen = $derived(notes.find(({ id }) => id === session.selected));
/** What the row of `one`, which says `text`, tells. */
function saying({ change, note, text: now }: HeldNote, text: string): string {
  const said = [note.author, text].filter((part) => part !== "").join(": ");
  const none = note.kind === "Link" ? (now === null && change === undefined ? GONE : "No address") : "No text";
  const count = note.replies.length;
  const its = count > 0 ? [counted(count, "reply", "replies")] : [];
  const more = note.repliesAll ? [] : [count > 0 ? "Maybe more replies" : "Maybe replies"];
  return [said || none, ...its, ...more].join(" · ");
}

const invalid = steady(() => (chosen?.problem ?? null) !== null);
</script>

{#if notes.length > 0}
  <section class="stack" aria-label="Already in file">
    <h4 class="legend">Already in file</h4>
    <ul class="edits">
      {#each notes as one (one.id)}
        {const number = $derived(session.notesHere.indexOf(one) + 1)}
        {const text = $derived(one.change ?? one.text ?? "")}
        <li>
          <Button
            class="edit-row"
            aria-current={session.selected === one.id ? "true" : undefined}
            onclick={() => onAsk(one)}
            {@attach asking(session, rowOf(one.id))}
          >
            <span>{one.name}</span>
            <span class="hint">{saying(one, text)}</span>
          </Button>
          <Told
            blocked={busy}
            icon="delete"
            label={`Delete ${lowered(one.name)} ${number}`}
            onclick={() => session.amend(one, null)}
            tip="Delete"
          />
        </li>
        {#if one === chosen}
          {const fixed = $derived(one.note.fixed)}
          <li>
            <Field invalid={invalid()}>
              <FieldLabel>{one.note.kind === "Link" ? "Leads to" : `Text of ${lowered(one.name)}`}</FieldLabel>
              <Textarea
                autoResize
                disabled={fixed !== null}
                rows={one.note.kind === "Link" ? 1 : 2}
                value={text}
                onValueChange={(value) => session.amend(one, value)}
                {@attach asking(session, one.id)}
              />
              {#if fixed !== null}
                <FieldDescription>{fixed}</FieldDescription>
              {/if}
              <FieldError>{one.problem}</FieldError>
            </Field>
          </li>
        {/if}
      {/each}
    </ul>
  </section>
{/if}
{#if session.unnoted}
  <p class="hint">Some annotations in the file cannot be read, so they are not shown.</p>
{/if}

<style>
li :global([data-slot="field"]) {
  flex: 1;
}

li :global(textarea) {
  width: 100%;
}
</style>
