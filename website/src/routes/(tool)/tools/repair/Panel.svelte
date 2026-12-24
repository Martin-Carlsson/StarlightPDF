<script lang="ts">
import { announce } from "@ui-sdk/core";
import { onMount } from "svelte";
import { desk } from "../../desk/desk.svelte.ts";
import { pdfsOf, pristine } from "../../desk/file.ts";
import { counted } from "../../desk/names.ts";
import type { PdfSource } from "../../desk/source.ts";
import LossNote from "../../parts/LossNote.svelte";
import { namesOf, noted } from "../../parts/text.ts";
import type { PanelProps } from "../../tools.ts";
import PanelForm from "../PanelForm.svelte";
import { checker, run } from "./checker.svelte.ts";
import { repair } from "./repair.ts";
import { countOf, detailOf, plainOf } from "./report.ts";
import { keepUnrepaired, type Report, reportOf, unrepairedIn } from "./reports.svelte.ts";

const NONE = "No problems found";

const { close: _ }: PanelProps = $props();

/** The targets that Repair tried and left as they were. */
const stuck = $derived(
  desk.targets.flatMap((file) => {
    const report = unrepairedIn(file);
    return report ? [{ count: countOf(report), key: file.id, name: file.name, report }] : [];
  }),
);
const others = $derived(desk.targets.filter((file) => unrepairedIn(file) === null));
/** Of each PDF that the other targets have pages of. */
const reports = $derived(
  [...new Set(others.flatMap(pdfsOf))].map((source) => {
    const report = reportOf(source);
    return { ...report, count: countOf(report), name: nameOf(source), source };
  }),
);
const faulty = $derived(reports.filter(({ count }) => count > 0));
const damaged = $derived(others.filter((file) => pdfsOf(file).some((source) => countOf(reportOf(source)) > 0)));
const unread = $derived(reports.filter(({ complete }) => !complete));
const skipped = $derived(unread.filter(({ source }) => checker.skipped.has(source.id)));
const failed = $derived(unread.flatMap(({ source }) => checker.failed.get(source.id) ?? []));
const toRead = $derived(
  unread.map(({ source }) => source).filter(({ id }) => !(checker.skipped.has(id) || checker.failed.has(id))),
);
const unrepaired = $derived(
  `${counted(
    stuck.reduce((sum, { count }) => sum + count, 0),
    "problem",
  )} could not be repaired`,
);
const summary = $derived.by(() => {
  if (desk.targets.length === 0) {
    return "No files to check";
  }
  if (reports.length + stuck.length === 0) {
    return "Images and blank pages have nothing to repair";
  }
  const count = faulty.reduce((sum, report) => sum + report.count, 0);
  if (count > 0) {
    return `${counted(count, "problem")} found${toRead.length > 0 ? " so far" : ""}`;
  }
  if (toRead.length > 0) {
    return "Looking for problems";
  }
  if (skipped.length + failed.length > 0) {
    return "No problems found in what was checked";
  }
  if (stuck.length > 0) {
    return unrepaired;
  }
  return reports.some(({ repaired }) => repaired) ? "Repaired" : NONE;
});
const blocked = $derived.by(() => {
  if (reports.length + stuck.length === 0) {
    return summary;
  }
  if (damaged.length + skipped.length > 0) {
    return null;
  }
  return stuck.length > 0 ? unrepaired : (run.told?.done?.join(" ") ?? summary);
});

onMount(() => checker.reset());

$effect(() => {
  if (toRead.length > 0 && checker.job === null) {
    checker.start(toRead, nameOf);
  }
});

$effect(() => {
  // What was found so far is not worth hearing.
  if (toRead.length === 0) {
    announce(summary);
  }
});

/** The name of the one target that is `source`, else its own. */
function nameOf(source: PdfSource): string {
  const [first, second] = desk.targets.filter((file) => pdfsOf(file).includes(source));
  return first && !second && pristine(first) ? first.name : source.name;
}

async function apply(): Promise<void> {
  const { targets } = desk;
  await run.start(
    "Repairing",
    async (job) => repair(job, targets),
    ({ failed: refused, made, stuck: left }) => {
      for (const [file, report] of left) {
        keepUnrepaired(file, report);
      }
      if (made.size > 0) {
        desk.swap(
          new Map([...made].map(([file, one]) => [file, [one]])),
          noted(`Repaired ${counted(made.size, "file")}`, [...made.keys()]),
        );
      } else if (left.size === 0) {
        desk.note = NONE;
      }
      if (left.size > 0) {
        const why = new Set([...left.values()].flatMap(({ problems }) => problems.map(plainOf)));
        const note = `${counted(left.size, "file")} not repaired`;
        desk.refuse(
          `Could not repair ${namesOf([...left.keys()])}`,
          [...why].join(" "),
          made.size > 0 ? `${desk.note}, ${note}` : note,
        );
      }
      return {
        failed: refused,
        ...(made.size > 0 && { done: [`Repaired ${namesOf([...made.keys()])}.`] }),
      };
    },
  );
}
</script>

{#snippet found(name: string, { dropped, problems }: Pick<Report, "dropped" | "problems">, count: string)}
  <section>
    <h3>{name}</h3>
    {#if faulty.length + stuck.length > 1}
      <p class="hint">{count}</p>
    {/if}
    <ul>
      {#each Map.groupBy(problems, plainOf) as [text, [first, ...more]] (text)}
        <li>
          <p>{text}</p>
          {#if first}
            <p class="hint">{detailOf(first)}{more.length > 0 ? `, and ${more.length} more like it` : ""}</p>
          {/if}
        </li>
      {/each}
      {#if dropped > 0}
        <li>{dropped} more, not listed</li>
      {/if}
    </ul>
  </section>
{/snippet}

<PanelForm action="Repair now" {blocked} changes={damaged} job={desk.job ?? checker.job} onApply={apply} {run}>
  {#if summary !== blocked && !run.told?.done}
    <p>{summary}</p>
  {/if}
  {#each faulty as { count, name, source, ...report } (source)}
    {@render found(name, report, `${counted(count, "problem")} found`)}
  {/each}
  {#each stuck as { count, key, name, report } (key)}
    {@render found(name, report, `${counted(count, "problem")} could not be repaired`)}
  {/each}
  {#each failed as { name, why }, index (index)}
    <p class="failed">Could not check {name}: {why}</p>
  {/each}
  {#if skipped.length > 0}
    <p>Not checked: {namesOf(skipped)}.</p>
  {/if}
  <LossNote files={damaged} />
</PanelForm>

<style>
section,
ul {
  display: grid;
  gap: 0.5rem;
}

h3 {
  font-weight: 600;
}

section,
.failed {
  overflow-wrap: anywhere;
}
</style>
