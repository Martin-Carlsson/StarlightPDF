<script lang="ts">
import {
  Autocomplete,
  AutocompleteContent,
  AutocompleteInput,
  AutocompleteItem,
  AutocompleteList,
} from "@ui-sdk/svelte/autocomplete";
import { Button } from "@ui-sdk/svelte/button";
import { Checkbox, CheckboxGroup, CheckboxIndicator } from "@ui-sdk/svelte/checkbox";
import { Field, FieldControl, FieldDescription, FieldError, FieldLabel } from "@ui-sdk/svelte/field";
import { Input } from "@ui-sdk/svelte/input";
import { Label } from "@ui-sdk/svelte/label";
import { Radio, RadioGroup, RadioIndicator } from "@ui-sdk/svelte/radio";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@ui-sdk/svelte/select";
import { Textarea } from "@ui-sdk/svelte/textarea";
import Icon from "../parts/Icon.svelte";
import { asking } from "./asking.ts";
import { isOn, offOf, stateOf } from "./fields.ts";
import { isButton } from "./fillable.ts";
import type { HeldField, Session } from "./session.svelte.ts";
import Told from "./Told.svelte";

// The fields of the form on the page shown.
interface Props {
  /** Why nothing can change now; null if it can. */
  busy: string | null;
  session: Session;
}

const { busy, session }: Props = $props();
const fields = $derived(session.fieldsHere?.filter(({ change }) => change !== null) ?? null);
const others = $derived(session.fields.some(({ file, page }) => file === session.file && page !== session.page));

function what(one: HeldField): string {
  const { change, field, page } = one;
  const { kind, required, value, why } = field;
  const parts = [
    why,
    why === null && isButton(kind) && change === undefined && isOdd(one) && `“${value}” is none of its choices`,
    required && "Required",
    page === null && "Shows on no page",
    why === null && kind === "List" && "At least one",
  ];
  return parts.filter((part) => typeof part === "string").join(". ");
}

/** Whether a field has in its file what is none of its choices. */
function isOdd({ field }: HeldField): boolean {
  const { choices, kind, value } = field;
  return value !== "" && !choices.includes(value) && (!isButton(kind) || isOn(field, value));
}

/** The choices of a field, and what it has in its file if that is none of them. */
function choicesOf(one: HeldField): readonly string[] {
  const { choices, value } = one.field;
  return isOdd(one) ? [value, ...choices] : choices;
}

/** Changes which boxes of a field are ticked: of a checkbox, whose boxes look on in ways of their own, one at most. */
function tick(one: HeldField, was: readonly string[], next: readonly string[]): void {
  const { field } = one;
  const value =
    field.kind === "Checkbox" ? (next.find((choice) => !was.includes(choice)) ?? offOf(field)) : next.join("\n");
  session.amend(one, value);
}

/** Points out the field that has the focus. */
function point({ id, page }: HeldField): void {
  session.selected = page === null ? null : id;
}
</script>

{#snippet control(one: HeldField)}
  {const { free, kind, many, why } = $derived(one.field)}
  {const value = $derived(one.change ?? one.field.value)}
  {const disabled = $derived((why ?? busy) !== null)}
  {const [first, second] = $derived(one.field.choices)}
  {#if kind === "Checkbox" && second === undefined && (first === undefined || !isOdd(one))}
    <Checkbox
      checked={isOn(one.field, value)}
      {disabled}
      onfocus={() => point(one)}
      onCheckedChange={(next) => session.amend(one, next && first !== undefined ? first : offOf(one.field))}
      {@attach asking(session, one.id)}
    >
      <CheckboxIndicator><Icon name="check" /></CheckboxIndicator>
    </Checkbox>
  {:else if kind === "Checkbox" || (kind === "List" && many)}
    {const isTick = $derived(kind === "Checkbox")}
    {const ticked = $derived(isTick ? (isOn(one.field, value) ? [value] : []) : value === "" ? [] : value.split("\n"))}
    <CheckboxGroup {disabled} value={ticked} onValueChange={(next) => tick(one, ticked, next)}>
      {#each isTick ? choicesOf(one) : one.field.choices as choice, index (choice)}
        <Label>
          <Checkbox value={choice} onfocus={() => point(one)} {@attach index === 0 && asking(session, one.id)}>
            <CheckboxIndicator><Icon name="check" /></CheckboxIndicator>
          </Checkbox>
          {stateOf(choice)}
        </Label>
      {/each}
    </CheckboxGroup>
  {:else if kind === "Radio"}
    <RadioGroup
      {disabled}
      value={isOn(one.field, value) ? value : null}
      onValueChange={(next) => next !== null && session.amend(one, next)}
    >
      {#each choicesOf(one) as choice, index (choice)}
        {const asked = $derived(isOn(one.field, value) ? choice === value : index === 0)}
        <Label>
          <Radio value={choice} onfocus={() => point(one)} {@attach asked && asking(session, one.id)}>
            <RadioIndicator />
          </Radio>
          {stateOf(choice)}
        </Label>
      {:else}
        <Radio aria-label={one.name} value=""><RadioIndicator /></Radio>
      {/each}
    </RadioGroup>
  {:else if kind === "Button"}
    <FieldControl {disabled}>
      {#snippet render({ props })}
        <Button {...props}>{one.name}</Button>
      {/snippet}
    </FieldControl>
  {:else if kind === "Signature"}
    <Input class="signature" {disabled} {value} />
  {:else if kind === "Text" || (disabled && !(kind === "Dropdown" || kind === "List"))}
    {#if many || value.includes("\n")}
      <Textarea
        autoResize
        rows={2}
        {disabled}
        {value}
        onfocus={() => point(one)}
        onValueChange={(next) => session.amend(one, next)}
        {@attach asking(session, one.id)}
      />
    {:else}
      <Input
        autocomplete="off"
        {disabled}
        {value}
        onfocus={() => point(one)}
        onValueChange={(next) => session.amend(one, next)}
        {@attach asking(session, one.id)}
      />
    {/if}
  {:else if free}
    <Autocomplete {value} onValueChange={(next) => session.amend(one, next)}>
      <AutocompleteInput {disabled} onfocus={() => point(one)} {@attach asking(session, one.id)} />
      <AutocompleteContent>
        <AutocompleteList>
          {#each one.field.choices as choice (choice)}
            <AutocompleteItem value={choice}>{choice}</AutocompleteItem>
          {/each}
        </AutocompleteList>
      </AutocompleteContent>
    </Autocomplete>
  {:else}
    <Select
      items={choicesOf(one).map((choice) => ({ label: choice, value: choice }))}
      {disabled}
      value={value === "" ? null : value}
      onValueChange={(next) => next !== null && session.amend(one, next)}
    >
      <SelectTrigger onfocus={() => point(one)} {@attach asking(session, one.id)}>
        <SelectValue placeholder="None" />
        <Icon name="chevron" />
      </SelectTrigger>
      <SelectContent>
        {#each choicesOf(one) as choice (choice)}
          <SelectItem value={choice}>{choice}</SelectItem>
        {/each}
      </SelectContent>
    </Select>
  {/if}
{/snippet}

{#if fields === null}
  <p class="hint">Reading the form…</p>
{:else if fields.length === 0}
  <p class="empty">{session.unformed ?? (others ? "No fields on this page." : "The file has no form fields.")}</p>
{:else}
  <ul class="fields">
    {#each fields as one, index (one.id)}
      {const about = $derived(what(one))}
      {const before = $derived(fields[index - 1])}
      <!-- One that cannot be filled has nothing to focus. -->
      <li
        data-current={session.selected === one.id ? "" : undefined}
        {@attach one.field.why !== null && asking(session, one.id)}
      >
        <Field invalid={one.problem !== null}>
          <FieldLabel>{one.name}</FieldLabel>
          {@render control(one)}
          {#if about !== ""}
            <FieldDescription class={before && what(before) === about ? "again" : undefined}>{about}</FieldDescription>
          {/if}
          <FieldError>{one.problem}</FieldError>
        </Field>
        <Told
          blocked={busy}
          icon="delete"
          label={`Delete field ${one.name}`}
          onclick={() => session.amend(one, null)}
          tip="Delete the field"
        />
      </li>
    {/each}
  </ul>
  {#if fields.some(({ field }) => field.computed)}
    <p class="hint">The form’s own sums and checks do not run here.</p>
  {/if}
{/if}

<style>
.fields {
  display: grid;
  gap: 0.75rem;
  list-style: none;
}

li {
  position: relative;
  display: grid;
  grid-template-columns: minmax(0, 1fr) auto;
  gap: 0.375rem;
  align-items: start;
  padding-inline-start: 0.5rem;
  border-inline-start: 2px solid transparent;

  &[data-current] {
    border-color: var(--ui-primary);
  }
}

li :global(:is([data-slot="field"], [data-slot="select-trigger"], input:not([type="checkbox"]))) {
  width: 100%;
}

/* Said once in a row, but always to a screen reader. */
li :global(.again) {
  position: absolute;
  width: 1px;
  height: 1px;
  overflow: hidden;
  clip-path: inset(50%);
}

li :global(input.signature[data-slot="input"]:disabled) {
  background: none;
  border-color: transparent transparent currentcolor;
  border-radius: 0;
  box-shadow: none;
}

li :global(:is([data-slot="checkbox-group"], [data-slot="radio-group"])) {
  display: grid;
  gap: 0.375rem;
}
</style>
