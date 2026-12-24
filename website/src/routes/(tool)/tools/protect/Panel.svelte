<script lang="ts">
import { Checkbox, CheckboxGroup, CheckboxIndicator } from "@ui-sdk/svelte/checkbox";
import { FieldLegend, FieldSet } from "@ui-sdk/svelte/field";
import { Label } from "@ui-sdk/svelte/label";
import { SegmentedControl, SegmentedControlIndicator, SegmentedControlItem } from "@ui-sdk/svelte/segmented-control";
import { desk } from "../../desk/desk.svelte.ts";
import { type DeskFile, locked } from "../../desk/file.ts";
import Icon from "../../parts/Icon.svelte";
import LossNote from "../../parts/LossNote.svelte";
import { namesOf, noted } from "../../parts/text.ts";
import type { PanelProps } from "../../tools.ts";
import PanelForm from "../PanelForm.svelte";
import PasswordField from "./PasswordField.svelte";
import { isSame, protect, SAME } from "./protect.ts";
import { ALLOWED, run, settings } from "./settings.svelte.ts";

const { close }: PanelProps = $props();

// Only here: they are gone with the panel.
let user = $state("");
let owner = $state("");
let userProblem: string | null = $state(null);
let ownerProblem: string | null = $state(null);
let visible = $state(false);
/** Whether the passwords of `key` are the same to its cipher. */
let compared: { readonly key: string; readonly same: boolean } | null = $state.raw(null);

/** Comments need forms to be allowed too (ISO 32000-2:2020, Table 22). */
const forms = $derived(settings.allowed.includes("FillForms"));
const denied = $derived(
  ALLOWED.map(({ value }) => value).filter(
    (value) => !settings.allowed.includes(value) || (value === "Annotate" && !forms),
  ),
);
const restricted = $derived(denied.length > 0);
const key = $derived(JSON.stringify([settings.cipher, user, owner]));
/** Those that have a protection now. */
const replaced = $derived(desk.targets.filter(locked));
const blocked = $derived.by(() => {
  if (desk.targets.length === 0) {
    return "No files to protect";
  }
  if (userProblem !== null || (restricted && ownerProblem !== null)) {
    return "Correct the password first";
  }
  if (!restricted) {
    return user === "" ? "Enter a password, or untick what others may not do" : null;
  }
  if (owner === "") {
    return "Enter a password to change permissions";
  }
  if (user === "") {
    return null;
  }
  if (compared?.key !== key) {
    return "Checking the passwords";
  }
  return compared.same ? SAME : null;
});

$effect(() => {
  const [cipher, one, other, now] = [settings.cipher, user, owner, key];
  let current = true;
  if (restricted && one !== "" && other !== "" && userProblem === null && ownerProblem === null) {
    isSame(cipher, one, other)
      // What it does not take its field says, and `protect` checks again.
      .catch(() => false)
      .then((same) => {
        if (current) {
          compared = { key: now, same };
        }
      })
      .catch(reportError);
  }
  return () => {
    current = false;
  };
});

/** `files` as they lose things by it: their protection is made anew. */
function open(files: readonly DeskFile[]): DeskFile[] {
  return files.map((file) => ({ ...file, unlocked: true }));
}

async function apply(): Promise<void> {
  const { targets } = desk;
  const protection = { cipher: settings.cipher, denied, owner: restricted ? owner : "", user };
  await run.start(
    "Protecting",
    async (job) => protect(job, targets, protection),
    ({ failed, made }) => {
      if (made.size > 0) {
        const files = [...made.keys()];
        desk.swap(
          new Map([...made].map(([file, one]) => [file, [one]])),
          noted(`Protected ${namesOf(files)}`, open(files)),
        );
        close();
      }
      return { failed };
    },
  );
}
</script>

<PanelForm action="Protect now" {blocked} changes={desk.targets} onApply={apply} {run}>
  <PasswordField
    cipher={settings.cipher}
    label="Password to open"
    toggle
    bind:problem={userProblem}
    bind:value={user}
    bind:visible
  />
  <FieldSet>
    <FieldLegend>Others may</FieldLegend>
    <CheckboxGroup
      class="stack"
      aria-label="Others may"
      value={settings.allowed.filter((value) => forms || value !== "Annotate")}
      onValueChange={(allowed) => {
        settings.allowed = allowed;
      }}
    >
      {#each ALLOWED as { label, value } (value)}
        <Label>
          <Checkbox {value} disabled={value === "Annotate" && !forms}>
            <CheckboxIndicator><Icon name="check" /></CheckboxIndicator>
          </Checkbox>
          {label}
        </Label>
      {/each}
    </CheckboxGroup>
  </FieldSet>
  {#if restricted}
    <PasswordField
      cipher={settings.cipher}
      label="Password to change permissions"
      bind:problem={ownerProblem}
      bind:value={owner}
      bind:visible
    />
  {/if}
  <SegmentedControl
    aria-label="Encryption"
    value={settings.cipher}
    onValueChange={(chosen) => {
      settings.cipher = chosen === "Aes128" ? "Aes128" : "Aes256";
    }}
  >
    <SegmentedControlIndicator />
    <SegmentedControlItem value="Aes256">AES-256</SegmentedControlItem>
    <SegmentedControlItem value="Aes128">Older readers</SegmentedControlItem>
  </SegmentedControl>
  {#if settings.cipher === "Aes128"}
    <p class="hint">AES-128, which is weaker.</p>
  {/if}
  {#snippet summary()}
    <p>A forgotten password cannot be recovered.</p>
    {#if restricted}
      <p>Some apps ignore what others may not do.</p>
    {/if}
    {#if replaced.length > 0}
      <p class="replaces">Replaces the protection of {namesOf(replaced)}.</p>
    {/if}
    <LossNote files={open(desk.targets)} />
  {/snippet}
</PanelForm>

<style>
.replaces {
  overflow-wrap: anywhere;
}
</style>
