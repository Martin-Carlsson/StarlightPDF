<script lang="ts">
import Icon from "../parts/Icon.svelte";
import type { IconName } from "../parts/icons.ts";
import { reportOf, unrepairedIn } from "../tools/repair/reports.svelte.ts";
import { desk } from "./desk.svelte.ts";
import { type DeskFile, locked, lossesOf, pdfsOf, pristine, untouched } from "./file.ts";
import { keeper } from "./keep.svelte.ts";
import { counted } from "./names.ts";
import { lostBookmarks } from "./outline.ts";

interface Mark {
  readonly icon: IconName;
  readonly kind: "loss" | "not-kept" | "password" | "problems" | "repaired" | "signature" | "signed" | "unlocked";
  readonly text: string;
}

const LIST = new Intl.ListFormat("en");

const { file }: { file: DeskFile } = $props();

const marks: readonly Mark[] = $derived.by(() => {
  const found: Mark[] = [];
  const missed: Mark[] = keeper.misses(file) ? [{ icon: "device", kind: "not-kept", text: "Not remembered" }] : [];
  // What is in it is known only once it is open.
  if (desk.whyShut(file) === "password") {
    return [{ icon: "lock", kind: "password", text: "Password" }, ...missed];
  }
  const whole = pristine(file);
  if (locked(file)) {
    found.push({ icon: "lock", kind: "password", text: whole?.asks ? "Password" : "Restricted" });
  } else if (whole?.encrypted) {
    found.push({ icon: "unlock", kind: "unlocked", text: whole.asks ? "Password removed" : "Restrictions removed" });
  }
  const reports = pdfsOf(file).map(reportOf);
  const problems = reports.reduce((sum, { dropped, problems: { length } }) => sum + length + dropped, 0);
  const left = unrepairedIn(file);
  if (left) {
    const text = `${counted(left.problems.length + left.dropped, "problem")} could not be repaired`;
    found.push({ icon: "repair", kind: "problems", text });
  } else if (problems > 0) {
    found.push({ icon: "repair", kind: "problems", text: `${counted(problems, "problem")} found` });
  } else if (reports.some(({ complete, repaired }) => complete && repaired)) {
    found.push({ icon: "check", kind: "repaired", text: "Repaired" });
  }
  if (whole?.broken) {
    found.push({ icon: "forms", kind: "signature", text: "Signature broken" });
  } else if (pdfsOf(file).some(({ signed }) => signed)) {
    found.push(
      untouched(file)
        ? { icon: "forms", kind: "signed", text: "Signed" }
        : { icon: "forms", kind: "signature", text: "Signature will break" },
    );
  }
  found.push(...missed);
  const { lost, of } = lostBookmarks(file);
  const losses = [...(lost > 0 ? [`${lost} of ${counted(of, "bookmark")}`] : []), ...lossesOf(file)];
  if (losses.length > 0) {
    found.push({ icon: "warning", kind: "loss", text: `Loses ${LIST.format(losses)}` });
  }
  return found;
});
</script>

{#if marks.length > 0}
  <ul class="tray-marks">
    {#each marks as { icon, kind, text } (kind)}
      <li class="tray-mark" data-mark={kind}>
        <Icon name={icon} />
        {text}
      </li>
    {/each}
  </ul>
{/if}
