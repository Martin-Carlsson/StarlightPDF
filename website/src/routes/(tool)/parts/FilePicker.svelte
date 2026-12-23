<script lang="ts">
import { FileInput, FileInputDropzone } from "@ui-sdk/svelte/file-input";
import { toast } from "@ui-sdk/svelte/toast";
import { onMount } from "svelte";
import { workspace } from "../workspace.svelte.ts";
import { picker } from "./picker.ts";

// Takes files picked, and those dropped anywhere on the page.

// Prerendered, its hidden input has a style attribute, which the CSP blocks.
let mounted = $state(false);
onMount(() => {
  mounted = true;
});
</script>

{#if mounted}
  <FileInput
    accept={[".pdf", ".jpg", ".jpeg", ".png"]}
    announcement={() => null}
    class="file-picker"
    controller={picker}
    multiple
    onReject={(rejected) => {
      toast.error(`Not a PDF, JPEG or PNG: ${rejected.map(({ file }) => file.name).join(", ")}`);
    }}
    onValueChange={(_, details) => {
      details.cancel();
      workspace.add(details.added);
    }}
    value={[]}
  >
    <FileInputDropzone class="drop-overlay" target="document">Drop to add</FileInputDropzone>
  </FileInput>
{/if}
