<script lang="ts">
import { Popover, PopoverClose, PopoverContent, PopoverTitle, PopoverTrigger } from "@ui-sdk/svelte/popover";
import Icon from "../parts/Icon.svelte";
import Tip from "../parts/Tip.svelte";
import Keep from "./Keep.svelte";
import { keeper } from "./keep.svelte.ts";
import RemoveAll from "./RemoveAll.svelte";

// Says that nobody else gets the files, and more of that. tests/tool-privacy.test.mts holds the page to it: change both.

const uid = $props.id();
</script>

<div class="privacy" data-keeping={keeper.state}>
  <p id={uid} class="promise"><Icon name="device" />Your files stay on your device</p>
  <Popover presentation="auto">
    <PopoverTrigger class="promise-key" aria-describedby={uid}>Read more</PopoverTrigger>
    <PopoverContent class="panel">
      <header class="panel-header">
        <PopoverTitle>Your files stay on your device</PopoverTitle>
        <Tip label="Close">
          {#snippet trigger(props: Record<string, unknown>)}
            <PopoverClose {...props}><Icon name="close" /></PopoverClose>
          {/snippet}
        </Tip>
      </header>
      <div class="panel-body">
        <p>Your browser does all the work, on this device. Your PDFs are never sent to us or to anyone else.</p>
        <p>
          {#if keeper.state === "none" && keeper.holds}
            What it remembered cannot be read, and may still be in this browser's own storage, also on this device. To
            delete it from there, remove all files.
          {:else if keeper.state === "none"}
            This browser cannot remember files: they are gone once you close this page.
          {:else if keeper.state === "off" || (keeper.state === "elsewhere" && !keeper.wanted)}
            It remembers no files now. If you switch on “Remember my files in this browser”, they are kept in this
            browser's own storage, also on this device.
          {:else}
            The files it remembers are kept in this browser's own storage, also on this device. To delete them from
            there, switch off “Remember my files in this browser”
            {#if keeper.state === "elsewhere"}
              here or in the other tab. They belong to that tab: “Remove all files” here removes files from this page
              only.
            {:else}
              or remove all files.
            {/if}
          {/if}
        </p>
        <p>Passwords are never stored.</p>
        <p>The code is open: <a href="https://github.com/Martin-Carlsson/StarlightPDF">read it on GitHub</a>.</p>
        <RemoveAll />
      </div>
    </PopoverContent>
  </Popover>
  <Keep about={uid} />
</div>
