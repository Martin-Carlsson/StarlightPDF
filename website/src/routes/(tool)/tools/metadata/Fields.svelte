<script lang="ts">
import { Button } from "@ui-sdk/svelte/button";
import { DateInput } from "@ui-sdk/svelte/date-input";
import { Field, FieldDescription, FieldLabel } from "@ui-sdk/svelte/field";
import { Input } from "@ui-sdk/svelte/input";
import { startHere } from "../../console/panels.ts";
import { desk } from "../../desk/desk.svelte.ts";
import { type DeskFile, pristine } from "../../desk/file.ts";
import { counted } from "../../desk/names.ts";
import SignatureNote from "../../parts/SignatureNote.svelte";
import {
  commonIn,
  DATES,
  dateOf,
  FIELDS,
  type Item,
  shownIn,
  timeOf,
  withFormer,
  withValue,
  zoneOf,
} from "./details.ts";

const DIFFERENT = "Different values";

/** The files whose details these are: each field is that of all. */
const { items }: { items: readonly Item[] } = $props();
const files = $derived(items.map(({ file }) => file));

/** Where the details are from, if that may surprise. */
const origin = $derived.by(() => {
  const [first, ...others] = items;
  if (!first || others.length > 0 || pristine(first.file)) {
    return null;
  }
  const { file } = first;
  if (file.origin) {
    return file.origin.name === file.name ? null : `These details are from ${file.origin.name}.`;
  }
  return [...FIELDS, ...DATES].every(({ key }) => shownIn(first, key) === "") ? "It has no details yet." : null;
});

type Key = (typeof DATES | typeof FIELDS)[number]["key"];

/** What each file had, by its id, in the fields that differed before the user typed. */
const former = new Map<Key, ReadonlyMap<string, DeskFile["info"]>>();
/** The field that the user emptied, which each file has as it was. */
let emptied: Key | null = $state(null);

function change(label: string, edit: (item: Item) => DeskFile, group = true): void {
  const changed = new Map(items.map((item) => [item.file.id, edit(item)]));
  desk.change(
    desk.files.map((file) => changed.get(file.id) ?? file),
    noteOf(label),
    group ? `${label} ${[...changed.keys()].join(" ")}` : undefined,
  );
}

function noteOf(label: string): string {
  const [first, ...others] = files;
  return `${label} of ${others.length > 0 ? counted(files.length, "file") : first?.name} changed`;
}

function type(key: Key, label: string, value: string): void {
  if (commonIn(items, key) === null) {
    if (value === "") {
      return;
    }
    former.set(key, new Map(files.map(({ id, info }) => [id, info])));
  }
  const had = former.get(key);
  if (value !== "" || !had) {
    emptied = null;
    change(label, (item) => withValue(item, key, value));
    return;
  }
  // Emptying it may be no more than a change of mind.
  emptied = key;
  change(label, ({ file }) => withFormer(file, key, had.get(file.id) ?? {}));
}

function clear(key: Key, label: string, event: MouseEvent): void {
  // The key goes with it.
  if (event.currentTarget instanceof Element) {
    event.currentTarget.closest("[data-slot=field]")?.querySelector<HTMLElement>("input, [tabindex='0']")?.focus();
  }
  emptied = null;
  former.delete(key);
  change(label, (item) => withValue(item, key, ""), false);
}

/** What is said under the date field `key`. */
function aboutDate(key: (typeof DATES)[number]["key"]): string | null {
  const date = commonIn(items, key);
  const zone = date === null ? null : zoneOf(date);
  if (date === null) {
    return DIFFERENT;
  }
  return zone === null ? null : `Time zone ${zone}`;
}
</script>

{#snippet question(key: Key, label: string)}
  {#if emptied === key && commonIn(items, key) === null}
    <div class="question">
      <p class="hint">Each file keeps its own.</p>
      <Button onclick={(event: MouseEvent) => clear(key, label, event)}>Clear in all {files.length} files</Button>
    </div>
  {/if}
{/snippet}

<div class="stack" {@attach startHere}>
  <SignatureNote {files} />
  {#if origin !== null}
    <p class="hint origin">{origin}</p>
  {/if}
  {#each FIELDS as { key, label } (key)}
    {const common = $derived(commonIn(items, key))}
    <Field>
      <FieldLabel>{label}</FieldLabel>
      <Input
        placeholder={common === null ? DIFFERENT : ""}
        value={common ?? ""}
        onValueChange={(value) => type(key, label, value)}
      />
      {@render question(key, label)}
    </Field>
  {/each}
  {#each DATES as { key, label } (key)}
    {const about = $derived(aboutDate(key))}
    <Field>
      <FieldLabel>{label}</FieldLabel>
      <DateInput
        granularity="second"
        value={timeOf(commonIn(items, key) ?? "")}
        onValueChange={(time) => type(key, `${label} date`, time === null ? "" : dateOf(items, key, time))}
      />
      {@render question(key, `${label} date`)}
      {#if about !== null}
        <FieldDescription>{about}</FieldDescription>
      {/if}
    </Field>
  {/each}
  <p class="hint">Some files hold a second copy of these details, which some programs show. It is not changed.</p>
</div>

<style>
.question {
  display: flex;
  flex-wrap: wrap;
  gap: 0.75rem;
  align-items: center;
  justify-content: space-between;
}
</style>
