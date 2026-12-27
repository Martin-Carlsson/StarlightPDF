<script lang="ts">
import { Checkbox, CheckboxIndicator } from "@ui-sdk/svelte/checkbox";
import { Field, FieldError, FieldLabel } from "@ui-sdk/svelte/field";
import { FileInput, FileInputTrigger } from "@ui-sdk/svelte/file-input";
import { Input } from "@ui-sdk/svelte/input";
import { Label } from "@ui-sdk/svelte/label";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@ui-sdk/svelte/select";
import { Textarea } from "@ui-sdk/svelte/textarea";
import { desk } from "../desk/desk.svelte.ts";
import { plainly } from "../library.ts";
import Icon from "../parts/Icon.svelte";
import { steady } from "../parts/steady.svelte.ts";
import { asking } from "./asking.ts";
import Choice from "./Choice.svelte";
import Colour from "./Colour.svelte";
import { type Edit, type Family, fontLike, plainName, type Shape } from "./edits.ts";
import { readFont } from "./retype.ts";
import { type Looks, PUTS, type Session } from "./session.svelte.ts";
import Whole from "./Whole.svelte";

// How what is selected on the page looks and what it says, else what the tool in hand puts there next.
const { session }: { session: Session } = $props();

const FAMILIES: { label: string; value: Family }[] = [
  { label: "Helvetica", value: "Helvetica" },
  { label: "Times", value: "Times" },
  { label: "Courier", value: "Courier" },
];
const PUT: Partial<Readonly<Record<Session["mode"], Edit["kind"]>>> = PUTS;
/** In points. */
const [MOST_SIZE, MOST_WIDTH] = [400, 72];
const CENTS = 100;
const MIXED = "Mixed";
/** Shapes whose box says all of them, so that one can become the other. */
const CLOSED_SHAPES = { ellipse: "Ellipse", rectangle: "Rectangle" } as const;
const SHAPES: Partial<Readonly<Record<Shape, string>>> = { ...CLOSED_SHAPES, line: "Line", pen: "Pen" };
const CLOSED: ReadonlySet<string> = new Set(Object.keys(CLOSED_SHAPES));
const WHITE = "#ffffff";

const { chosen, looks, paragraph, spans } = $derived(session);
const kind = $derived(chosen ? chosen.kind : PUT[session.mode]);
const text = $derived(chosen?.kind === "text" ? chosen : looks.text);
const shape = $derived(chosen?.kind === "shape" ? chosen : looks.shape);
const marking = $derived(chosen?.kind === "marking" ? chosen : looks.marking);
const note = $derived(chosen?.kind === "note" ? chosen : looks.note);
const retyped = $derived(chosen?.kind === "retype" ? chosen : undefined);
/** The fonts of the paragraph selected. */
const fonts = $derived(retyped?.font ? [retyped.font.name] : spans.map((span) => plainName(span.font)));
/** Null for several. */
const font = $derived(only(fonts));
const size = $derived(retyped?.fontSize ?? only(spans.map(({ fontSize }) => Math.round(fontSize * CENTS) / CENTS)));
const offered = $derived([
  ...(font ? [{ label: font, value: font }] : []),
  ...FAMILIES.filter(({ value }) => value !== font),
]);
/** What is typed in: a text put on the page, or a paragraph it has. */
const typed = $derived.by(() => {
  const [its, put] = [paragraph, chosen];
  if (its) {
    return { change: (value: string) => session.retype(its, { text: value }), id: its.id, text: its.says };
  }
  return put?.kind === "text"
    ? { change: (value: string) => session.change(put, { text: value }), id: put.id, text: put.text }
    : null;
});
/** What an input method composes there, until that is done. */
let composed = $state.raw<{ readonly now: string; readonly of: NonNullable<typeof typed> } | null>(null);
const pages = $derived((session.file?.pages ?? []).map(({ id }, index) => ({ label: `Page ${index + 1}`, value: id })));
/** What is wrong with it, once something was typed. */
const problem = $derived.by(() => {
  if (!chosen || (chosen.kind === "text" && chosen.text === "") || (chosen.kind === "note" && chosen.text === "")) {
    return;
  }
  return chosen.kind === "link" && chosen.leads === null && chosen.address === ""
    ? undefined
    : (session.problemOf(chosen) ?? undefined);
});

/** The one that all of `values` are; null if there is none. */
function only<Value>(values: readonly Value[]): Value | null {
  const [first = null, ...others] = new Set(values);
  return others.length === 0 ? first : null;
}

function type(now: string, { event }: { readonly event?: Event | undefined }): void {
  if (typed && event instanceof InputEvent && event.isComposing) {
    composed = { now, of: typed };
  } else {
    typed?.change(now);
  }
}

function endComposing(): void {
  const done = composed;
  composed = null;
  if (done && done.now !== done.of.text) {
    done.of.change(done.now);
  }
}

/** Has the paragraph selected in the font in `file`. */
async function chooseFont(file: File): Promise<void> {
  const its = paragraph;
  if (its) {
    try {
      session.retype(its, { font: await readFont(file) });
    } catch (error) {
      desk.refuse(`Cannot use ${file.name}`, plainly(error));
    }
  }
}

/** Has another tool of a kind in hand draw next, or with the hand, what is selected become it. */
function choose<K extends "marking" | "shape">(tool: K, how: Partial<Looks[K]>): void {
  if (session.mode !== "hand") {
    session.selected = null;
  }
  session.restyle(tool, how);
}
const invalid = steady(() => problem !== undefined);
</script>

{#if typed}
  <Field invalid={invalid()}>
    <FieldLabel>Text</FieldLabel>
    <Textarea
      autoResize
      rows={2}
      value={composed?.of.id === typed.id ? composed.now : typed.text}
      oncompositionend={endComposing}
      onValueChange={type}
      {@attach asking(session, typed.id)}
    />
    <FieldError>{problem}</FieldError>
  </Field>
{/if}
{#if paragraph}
  {#key paragraph.id}
    <Field>
      <FieldLabel>Font</FieldLabel>
      <Select
        items={offered}
        value={font || null}
        onValueChange={(family) =>
          family !== null &&
          family !== font &&
          session.retype(paragraph, { font: { file: null, name: fontLike(fonts[0] ?? "", family as Family) } })}
      >
        <SelectTrigger>
          <SelectValue placeholder={font === null ? MIXED : "Unnamed"} /><Icon name="chevron" />
        </SelectTrigger>
        <SelectContent>
          {#each offered as { label, value } (value)}
            <SelectItem {value}>{label}</SelectItem>
          {/each}
        </SelectContent>
      </Select>
    </Field>
    <FileInput
      accept={[".ttf", ".otf"]}
      announcement={() => null}
      onReject={(rejected) => {
        desk.refuse(
          "Cannot use it",
          `Not a TrueType or OpenType font: ${rejected.map(({ file }) => file.name).join(", ")}.`,
        );
      }}
      onValueChange={(_, details) => {
        details.cancel();
        for (const file of details.added) {
          chooseFont(file);
        }
      }}
      value={[]}
    >
      <FileInputTrigger>Choose font file…</FileInputTrigger>
    </FileInput>
    <Whole
      label="Size, points"
      max={MOST_SIZE}
      min={1}
      onChange={(fontSize) => session.retype(paragraph, { fontSize })}
      placeholder={size === null ? MIXED : undefined}
      value={size}
    />
    <Colour
      label="Colour"
      onChange={(color) => session.retype(paragraph, { color })}
      value={retyped?.color ?? only(spans.map(({ color }) => color))}
    />
  {/key}
{:else if kind === "text"}
  <div class="pair">
    <Field>
      <FieldLabel>Font</FieldLabel>
      <Select
        items={FAMILIES}
        value={text.family}
        onValueChange={(family) => family !== null && session.restyle("text", { family: family as Family })}
      >
        <SelectTrigger><SelectValue /><Icon name="chevron" /></SelectTrigger>
        <SelectContent>
          {#each FAMILIES as { label, value } (value)}
            <SelectItem {value}>{label}</SelectItem>
          {/each}
        </SelectContent>
      </Select>
    </Field>
    <Whole
      label="Size, points"
      max={MOST_SIZE}
      min={1}
      onChange={(size) => session.restyle("text", { size })}
      value={text.size}
    />
  </div>
  <div class="pair">
    <Label>
      <Checkbox checked={text.bold} onCheckedChange={(bold) => session.restyle("text", { bold: bold === true })}>
        <CheckboxIndicator />
      </Checkbox>
      Bold
    </Label>
    <Label>
      <Checkbox
        checked={text.italic}
        onCheckedChange={(italic) => session.restyle("text", { italic: italic === true })}
      >
        <CheckboxIndicator />
      </Checkbox>
      Italic
    </Label>
  </div>
  <Choice
    items={{ Start: "Left", Center: "Centre", End: "Right" }}
    label="Align"
    onChoose={(align) => session.restyle("text", { align })}
    value={text.align}
  />
  <Colour label="Colour" onChange={(color) => session.restyle("text", { color })} value={text.color} />
{:else if kind === "shape"}
  <!-- A line has no box to become, nor a pen. -->
  {const only = $derived(session.mode === "draw" ? SHAPES : CLOSED.has(shape.shape) ? CLOSED_SHAPES : null)}
  {#if only}
    <Choice items={only} label="Shape" onChoose={(next) => choose("shape", { shape: next })} value={shape.shape} />
  {/if}
  <Colour label="Line" onChange={(color) => session.restyle("shape", { color })} value={shape.color} />
  <Whole
    label="Line width, points"
    max={MOST_WIDTH}
    min={1}
    onChange={(width) => session.restyle("shape", { width })}
    value={shape.width}
  />
  {#if CLOSED.has(shape.shape)}
    <Label>
      <Checkbox
        checked={shape.fill !== null}
        onCheckedChange={(filled) => session.restyle("shape", { fill: filled === true ? WHITE : null })}
      >
        <CheckboxIndicator />
      </Checkbox>
      Fill
    </Label>
    {#if shape.fill !== null}
      <Colour label="Fill colour" onChange={(fill) => session.restyle("shape", { fill })} value={shape.fill} />
    {/if}
  {/if}
{:else if kind === "marking"}
  <Choice
    items={{ Highlight: "Highlight", Underline: "Underline", Strikeout: "Strike out" }}
    label="Mark with"
    onChoose={(markup) => choose("marking", { markup })}
    value={marking.markup}
  />
  <Colour label="Colour" onChange={(color) => session.restyle("marking", { color })} value={marking.color} />
  {#if chosen?.kind === "marking"}
    <Field>
      <FieldLabel>Comment, if any</FieldLabel>
      <Textarea
        autoResize
        rows={2}
        value={chosen.text}
        onValueChange={(value) => session.change(chosen, { text: value })}
        {@attach asking(session, chosen.id)}
      />
    </Field>
  {/if}
{:else if kind === "note"}
  {#if chosen?.kind === "note"}
    <Field invalid={invalid()}>
      <FieldLabel>Note</FieldLabel>
      <Textarea
        autoResize
        rows={3}
        value={chosen.text}
        onValueChange={(value) => session.change(chosen, { text: value })}
        {@attach asking(session, chosen.id)}
      />
      <FieldError>{problem}</FieldError>
    </Field>
  {/if}
  <Colour label="Colour" onChange={(color) => session.restyle("note", { color })} value={note.color} />
{:else if chosen?.kind === "link"}
  <Choice
    items={{ address: "Address", page: "Page of this file" }}
    label="Leads to"
    onChoose={(to) => session.change(chosen, { leads: to === "page" ? session.page : null })}
    value={chosen.leads === null ? "address" : "page"}
  />
  {#if chosen.leads === null}
    <Field invalid={invalid()}>
      <FieldLabel>Address</FieldLabel>
      <Input
        autocomplete="off"
        inputmode="url"
        placeholder="https://example.com"
        spellcheck={false}
        value={chosen.address}
        onValueChange={(address) => session.change(chosen, { address })}
        {@attach asking(session, chosen.id)}
      />
      <FieldError>{problem}</FieldError>
    </Field>
  {:else}
    <Field>
      <FieldLabel>Page</FieldLabel>
      <Select
        items={pages}
        value={chosen.leads}
        onValueChange={(leads) => leads !== null && session.change(chosen, { leads })}
      >
        <SelectTrigger><SelectValue /><Icon name="chevron" /></SelectTrigger>
        <SelectContent>
          {#each pages as { label, value } (value)}
            <SelectItem {value}>{label}</SelectItem>
          {/each}
        </SelectContent>
      </Select>
    </Field>
  {/if}
{/if}

<style>
.pair {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: 0.75rem;
  align-items: start;
}
</style>
