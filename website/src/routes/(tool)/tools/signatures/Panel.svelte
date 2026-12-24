<script lang="ts">
import { announce } from "@ui-sdk/core";
import { Accordion, AccordionHeader, AccordionItem, AccordionPanel, AccordionTrigger } from "@ui-sdk/svelte/accordion";
import { untrack } from "svelte";
import { startHere } from "../../console/panels.ts";
import { desk } from "../../desk/desk.svelte.ts";
import { untouched } from "../../desk/file.ts";
import type { PdfSource } from "../../desk/source.ts";
import Icon from "../../parts/Icon.svelte";
import { namesOf } from "../../parts/text.ts";
import type { PanelProps } from "../../tools.ts";
import { type Checked, checker, KINDS, STATES } from "./check.svelte.ts";
import { namesIn } from "./names.ts";
import { signedIn, whyNot } from "./scope.ts";

const TIME = new Intl.DateTimeFormat("en", { dateStyle: "medium", timeStyle: "short" });

const { close: _ }: PanelProps = $props();

const sources = $derived([...new Set(desk.targets.flatMap(signedIn))]);
const found = $derived(
  sources.flatMap((source) => {
    const signatures = checker.found.get(source);
    return signatures ? [{ name: nameIn(source), signatures, source }] : [];
  }),
);
const failed = $derived(
  sources.flatMap((source) => {
    const why = checker.failed.get(source);
    return why === undefined ? [] : [{ name: nameIn(source), why }];
  }),
);
const reading = $derived(found.length + failed.length < sources.length);
/** Those whose download has what was done here too. */
const changed = $derived(
  desk.targets.filter((file) => !untouched(file) && signedIn(file).some(({ signed }) => signed)),
);

$effect(() => {
  const wanted = sources;
  untrack(() => checker.read(wanted)).catch(reportError);
});

$effect(() => {
  if (!reading) {
    const count = found.reduce((sum, { signatures }) => sum + signatures.length, 0);
    announce(`${count} ${count === 1 ? "signature" : "signatures"}`);
  }
});

/** The name of the file that has `source`. */
function nameIn(source: PdfSource): string {
  return desk.targets.find((file) => signedIn(file).includes(source))?.name ?? source.name;
}

function titleOf({ info }: Checked): string {
  const { name } = namesIn(info?.signer ?? "");
  return name === "" ? "No name in the signature" : `Name in the signature: ${name}`;
}

/** What it says of itself. */
function factsOf({ info }: Checked): (readonly [label: string, text: string])[] {
  const { organization } = namesIn(info?.signer ?? "");
  const facts = [
    ["Kind", info ? KINDS[info.kind] : ""],
    ["Organization", organization],
    ["Reason", info?.reason ?? ""],
    ["Location", info?.location ?? ""],
    ["Contact", info?.contact ?? ""],
  ] as const;
  return facts.filter(([, text]) => text !== "");
}

/** `time` for people; as it is if it is none. */
function timeText(time: string): string {
  const date = new Date(time);
  return Number.isNaN(date.valueOf()) ? time : TIME.format(date);
}
</script>

<div class="stack">
  {#if whyNot() !== null}
    <p class="empty">{whyNot()}</p>
  {:else if reading}
    <p class="empty">Checking the signatures</p>
  {:else}
    <p class="hint">This checks whether the file changed, not who signed it or when.</p>
    <div class="stack" {@attach startHere}>
      {#each found as { name, signatures, source } (source)}
        <section class="signed">
          {#if desk.targets.length > 1}
            <h3>{name}</h3>
          {/if}
          <Accordion multiple defaultValue={signatures.length === 1 ? ["0"] : []}>
            {#each signatures as signature, index (index)}
              <AccordionItem value={String(index)}>
                <AccordionHeader>
                  <AccordionTrigger>
                    <span>
                      <span class="title">{titleOf(signature)}</span>
                      <span class="state" data-state={signature.state}>{STATES[signature.state]}</span>
                    </span>
                    <Icon name="chevron" />
                  </AccordionTrigger>
                </AccordionHeader>
                <AccordionPanel>
                  <dl>
                    {#if signature.info?.signingTime}
                      <div>
                        <dt>Time</dt>
                        <dd>
                          <time datetime={signature.info.signingTime}>{timeText(signature.info.signingTime)}</time>
                        </dd>
                      </div>
                    {/if}
                    {#each factsOf(signature) as [label, text] (label)}
                      <div>
                        <dt>{label}</dt>
                        <dd>{text}</dd>
                      </div>
                    {/each}
                  </dl>
                  {#if !signature.info?.signingTime && factsOf(signature).length === 0}
                    <p class="hint">It says nothing more that can be read.</p>
                  {/if}
                </AccordionPanel>
              </AccordionItem>
            {/each}
          </Accordion>
        </section>
      {/each}
    </div>
    {#each failed as { name, why }, index (index)}
      <p>Could not check {name}: {why}</p>
    {/each}
    {#if changed.length > 0}
      <p>Your changes will break the signatures of {namesOf(changed)}.</p>
    {/if}
  {/if}
</div>

<style>
.stack,
.signed {
  overflow-wrap: anywhere;
}

.signed {
  display: grid;
  gap: 0.5rem;
}

h3,
.title {
  font-weight: 600;
}

.title,
.state {
  display: block;
  text-align: start;
}

.state {
  font-weight: normal;
}

dl {
  display: grid;
  gap: 0.375rem;
  padding-top: 0.5rem;
}

dt {
  font-size: 0.75rem;
}
</style>
