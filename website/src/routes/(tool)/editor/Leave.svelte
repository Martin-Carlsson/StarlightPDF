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
import { Button } from "@ui-sdk/svelte/button";
import Told from "./Told.svelte";

// Asks what becomes of edits that are not applied.
interface Props {
  /** Why they cannot be applied; null if they can. */
  blocked: string | null;
  count: number;
  /** Whether pages were turned or deleted, which stays so. */
  paged: boolean;
}

const { blocked, count, paged }: Props = $props();
const question = createAlertDialogController<undefined, "apply" | "discard">();

/** The answer; undefined to keep editing. */
export async function ask(): Promise<"apply" | "discard" | undefined> {
  return (await question.open()).returnValue;
}
</script>

<AlertDialog controller={question}>
  <AlertDialogBackdrop />
  <AlertDialogContent>
    <AlertDialogTitle>{count === 1 ? "One edit is not applied" : `${count} edits are not applied`}</AlertDialogTitle>
    <AlertDialogDescription>
      {count === 1 ? "Once discarded, it is" : "Once discarded, they are"}
      gone.{paged ? " Pages you turned or deleted stay that way." : ""}
    </AlertDialogDescription>
    <div class="actions">
      <AlertDialogClose>Keep editing</AlertDialogClose>
      <Button onclick={() => question.close({ returnValue: "discard" })}>
        {count === 1 ? "Discard edit" : "Discard edits"}
      </Button>
      <Told {blocked} icon="check" onclick={() => question.close({ returnValue: "apply" })} primary>Apply</Told>
    </div>
  </AlertDialogContent>
</AlertDialog>
