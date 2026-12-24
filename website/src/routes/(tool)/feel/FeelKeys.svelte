<script lang="ts">
import speakerHigh from "@phosphor-icons/core/regular/speaker-high.svg?raw";
import speakerSlash from "@phosphor-icons/core/regular/speaker-slash.svg?raw";
import vibrate from "@phosphor-icons/core/regular/vibrate.svg?raw";
import { observe } from "@ui-sdk/core/observe";
import { onMount } from "svelte";
import { desk } from "../desk/desk.svelte.ts";
import FeelKey from "./FeelKey.svelte";
import { feel, pressed, released, typed } from "./feel.ts";
import { sound, vibration } from "./preferences.ts";

// The keys that switch sounds and vibration, and what makes both.

/** Phosphor has none crossed out. */
const stillIcon = vibrate.replace(
  "</svg>",
  '<path d="M48 40 208 216" fill="none" stroke="currentColor" stroke-linecap="round" stroke-width="16"/></svg>',
);

let sounds = $state(false);
let vibrates = $state(false);
let canVibrate = $state(false);

function read(): void {
  sounds = sound.get().value === "on";
  vibrates = vibration.get().value === "on";
}

onMount(() => {
  canVibrate = "vibrate" in navigator;
  read();
  const releases = [
    sound.subscribe(read),
    vibration.subscribe(read),
    // Each step of a slider under the hand.
    observe(
      ({ component, source }) => {
        if (component === "slider" && source !== "programmatic") {
          feel("tick");
        }
      },
      { live: true },
    ),
  ];
  return () => {
    for (const release of releases) {
      release();
    }
  };
});

$effect(() => {
  if (desk.happened) {
    feel(desk.happened.kind);
  }
});
</script>

<svelte:document onclickcapture={released} onkeydowncapture={typed} onpointerdowncapture={pressed} />

<div class="feel-keys">
  {#if canVibrate}
    <FeelKey
      class="vibration-key"
      icons={[stillIcon, vibrate]}
      label="Vibration"
      on={vibrates}
      sense="vibration"
      told={vibrates ? "Vibration is on. Press to turn it off." : "Vibration is off. Press to turn it on."}
    />
  {/if}
  <FeelKey
    icons={[speakerSlash, speakerHigh]}
    label="Sounds"
    on={sounds}
    sense="sound"
    told={sounds ? "Sounds are on. Press to turn them off." : "Sounds are off. Press to turn them on."}
  />
</div>
