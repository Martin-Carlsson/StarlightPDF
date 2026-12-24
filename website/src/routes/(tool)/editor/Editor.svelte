<script lang="ts">
import "./editor.css";
import { Dialog, DialogBackdrop, DialogContent, type DialogContentState } from "@ui-sdk/svelte/dialog";
import { afterEditor, editor } from "./open.ts";
import type { Session } from "./session.svelte.ts";
import Workspace from "./Workspace.svelte";

let workspace: ReturnType<typeof Workspace> | undefined = $state.raw();
</script>

<Dialog
  controller={editor}
  onOpenChange={(opened, details) => {
    const asked = opened ? null : workspace?.leave(details.reason === "escape-key");
    if (asked) {
      details.cancel();
      asked.then((agreed) => agreed && editor.close());
    }
  }}
>
  <DialogBackdrop />
  <DialogContent
    class="editor"
    finalFocus={afterEditor}
    initialFocus="content"
    onkeydown={(event: KeyboardEvent) => workspace?.press(event)}
  >
    {#snippet children({ payload }: DialogContentState<Session>)}
      {#if payload}
        <Workspace bind:this={workspace} close={() => editor.close()} session={payload} />
      {/if}
    {/snippet}
  </DialogContent>
</Dialog>
