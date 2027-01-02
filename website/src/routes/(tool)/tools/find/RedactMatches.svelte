<script lang="ts">
import {
  AlertDialog,
  AlertDialogBackdrop,
  AlertDialogClose,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogTitle,
  createAlertDialogController,
} from "@ui-sdk/svelte/alert-dialog";
import type { DialogContentState } from "@ui-sdk/svelte/dialog";
import { desk } from "../../desk/desk.svelte.ts";
import type { DeskFile } from "../../desk/file.ts";
import { counted } from "../../desk/names.ts";
import LossNote from "../../parts/LossNote.svelte";
import SignatureNote from "../../parts/SignatureNote.svelte";
import Tip from "../../parts/Tip.svelte";
import { listed, namesOf, noted } from "../../parts/text.ts";
import type { Failure } from "../in-file.ts";
import { refuseFailed } from "../run.svelte.ts";
import { finder } from "./finder.svelte.ts";
import { type Plan, plan, redact } from "./redact.ts";
import { matchesOf } from "./text.ts";

// The key that removes what is found, once it has said how much that is.
interface Props {
  /** Why it cannot; null if it can. */
  blocked: string | null;
  /** Whether some text is not searched. */
  missed: boolean;
}

/** How many pages with matches left are named. */
const SAID = 3;

const { blocked, missed }: Props = $props();
const question = createAlertDialogController<Plan, "confirm">();

/** How many pages have text that cannot be read. */
const dark = $derived(finder.gaps.length + finder.unreadable.length);

const redactable = $derived(finder.found.filter((found) => !finder.fixed.includes(found)));

/** The files among `made` in which `wanted` is still found, or may be, and where. */
function leftIn(made: Iterable<DeskFile>, wanted: string): Failure[] {
  return [...made].flatMap(({ name, pages }) =>
    pages.flatMap((page, index) => {
      const text = finder.textOf(page);
      const count = text === null || typeof text === "string" ? 0 : matchesOf(text, wanted).length;
      if (count > 0) {
        return [{ name, why: `${name}, page ${index + 1}, still has ${counted(count, "match", "matches")}.` }];
      }
      return page.source.kind === "pdf" && (text === null || typeof text === "string")
        ? [{ name, why: `${name}, page ${index + 1}, cannot be read again.` }]
        : [];
    }),
  );
}

async function ask(): Promise<void> {
  const { wanted } = finder;
  let ready: Plan | undefined;
  await desk.run("Preparing", async (job) => {
    ready = await plan(job, redactable);
    refuseFailed("Redacting", ready.failed);
  });
  // Unless something else is looked for by now.
  if (ready && ready.count > 0 && finder.wanted === wanted) {
    const { returnValue } = await question.open({ payload: ready });
    if (returnValue === "confirm") {
      await apply(ready, wanted);
    }
  }
}

async function apply({ matches, work }: Plan, wanted: string): Promise<void> {
  await desk.run("Redacting", async (job) => {
    const { failed, made } = await redact(job, work);
    // Read now, so that what is left shows at once.
    await finder.readPages(
      job,
      [...made.values()].flatMap(({ pages }) => pages),
    );
    job.goOn();
    const left = leftIn(made.values(), wanted);
    if (made.size > 0) {
      const files = [...made.keys()];
      const count = files.reduce((sum, file) => sum + (matches.get(file) ?? 0), 0);
      desk.swap(
        new Map([...made].map(([file, one]) => [file, [one]])),
        // No count of what is gone while any is there.
        noted(
          left.length > 0
            ? `Matches left in ${listed(left.map(({ name }) => name))}`
            : `${counted(count, "match", "matches")} redacted in ${namesOf(files)}`,
          files,
        ),
      );
    }
    if (left.length > 0) {
      desk.refuse(
        "Not all matches are gone",
        `${left
          .slice(0, SAID)
          .map(({ why }) => why)
          .join(" ")} Look at them, then redact again.`,
        desk.note,
      );
    }
    refuseFailed("Redacting", failed);
  });
}
</script>

<Tip
  label="Redact matches"
  plain
  why={blocked ?? (redactable.length === 0 ? "Nothing can be redacted on the pages with matches" : null)}
  onclick={ask}
>
  Redact matches…
</Tip>

<AlertDialog controller={question}>
  <AlertDialogBackdrop />
  <AlertDialogContent>
    {#snippet children({ payload }: DialogContentState<Plan>)}
      {#if payload}
        <AlertDialogTitle>Remove {counted(payload.count, "match", "matches")}?</AlertDialogTitle>
        <AlertDialogDescription>
          {payload.count === 1 ? "It is" : "They are"} on {counted(payload.pages, "page")} in
          {counted(payload.work.size, "file")}. Every word with a match goes whole, and a black box takes its place.
          {#if payload.others > 0}
            {counted(payload.others, "other word")} under the boxes
            {payload.others === 1 ? "loses" : "lose"}
            letters.
          {/if}
        </AlertDialogDescription>
        <p>
          Text split by a hyphen at a line end, over two pages, or in images, form fields, comments, bookmarks or
          details stays.{missed ? " Not all pages were searched." : ""}
        </p>
        {#if dark > 0}
          <p>Text on {counted(dark, "page")} cannot be read: matches in it stay.</p>
        {/if}
        {#if finder.fixed.length > 0}
          <p>
            Nothing can be redacted on
            {namesOf(finder.fixed.map(({ file, index }) => ({ name: `${file.name}, page ${index + 1}` })))}: matches
            there stay.
          </p>
        {/if}
        {#if !payload.whole}
          <p>Some annotations cannot be read; any that are redaction marks may still be applied.</p>
        {/if}
        <LossNote files={[...payload.work.keys()]} />
        <SignatureNote files={[...payload.work.keys()]} />
        <div class="actions">
          <AlertDialogClose>Cancel</AlertDialogClose>
          <AlertDialogClose data-variant="destructive" value="confirm">
            Redact {counted(payload.count, "match", "matches")}
          </AlertDialogClose>
        </div>
      {/if}
    {/snippet}
  </AlertDialogContent>
</AlertDialog>
