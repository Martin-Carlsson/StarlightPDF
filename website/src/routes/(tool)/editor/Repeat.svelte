<script lang="ts">
import { Button } from "@ui-sdk/svelte/button";
import {
  createDialogController,
  Dialog,
  DialogBackdrop,
  DialogClose,
  DialogContent,
  type DialogContentState,
  DialogTitle,
} from "@ui-sdk/svelte/dialog";
import { Label } from "@ui-sdk/svelte/label";
import { Radio, RadioGroup, RadioIndicator } from "@ui-sdk/svelte/radio";
import RangeField from "../parts/RangeField.svelte";
import { parseRanges } from "../ranges.ts";
import type { Listed } from "./session.svelte.ts";

// Asks which pages of its file get an edit too.
interface Props {
  onRepeat: (edit: Listed, pages: readonly string[]) => void;
}

const { onRepeat }: Props = $props();
const dialog = createDialogController<Listed>();
let which: string | null = $state("all");
let text = $state("");
let problem: string | undefined = $state();

export function ask(edit: Listed): void {
  which = "all";
  text = "";
  problem = undefined;
  dialog.open({ payload: edit });
}

function submit(event: SubmitEvent, edit: Listed): void {
  event.preventDefault();
  const { pages } = edit.file;
  const { error, parts } =
    which === "all" ? { error: null, parts: [pages.map((_, index) => index)] } : parseRanges(text, pages.length);
  if (parts === null) {
    problem = error;
    return;
  }
  dialog.close();
  onRepeat(
    edit,
    parts.flat().flatMap((index) => pages[index]?.id ?? []),
  );
}
</script>

<Dialog controller={dialog}>
  <DialogBackdrop />
  <DialogContent>
    {#snippet children({ payload }: DialogContentState<Listed>)}
      {#if payload}
        <DialogTitle>Repeat {payload.name.toLowerCase()} on pages</DialogTitle>
        <form class="stack" onsubmit={(event) => submit(event, payload)}>
          <RadioGroup aria-label="Pages" bind:value={which}>
            <Label
              ><Radio value="all"><RadioIndicator /></Radio>All {payload.file.pages.length} pages</Label
            >
            <Label
              ><Radio value="some"><RadioIndicator /></Radio>Some pages</Label
            >
          </RadioGroup>
          {#if which === "some"}
            <RangeField
              description={`Of ${payload.file.pages.length}`}
              label="Repeat on"
              placeholder={payload.file.pages.length < 9 ? `1-${Math.min(payload.file.pages.length, 3)}` : "1-3, 7-9"}
              {problem}
              bind:value={
                () => text,
                (value) => {
                  text = value;
                  problem = undefined;
                }
              }
            />
          {/if}
          <div class="actions">
            <DialogClose>Cancel</DialogClose>
            <Button type="submit" data-variant="solid">Repeat</Button>
          </div>
        </form>
      {/if}
    {/snippet}
  </DialogContent>
</Dialog>
