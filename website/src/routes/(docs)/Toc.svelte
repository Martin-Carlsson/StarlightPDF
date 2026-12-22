<script lang="ts">
import { on } from "svelte/events";
import { page } from "$app/state";
import type { Heading } from "./types.ts";

interface Props {
  headings: readonly Heading[];
}

const { headings }: Props = $props();
const THIRD = 3;
const SUBSECTION = 3;
let active: string | undefined = $state();

function current(id: string): "location" | undefined {
  if (active === id) {
    return "location";
  }
  return undefined;
}

// The section in view: the URL's heading while the page sits where a jump to it puts it, else the last heading above
// the top third of the viewport.
$effect(() => {
  const targets = headings
    .map(({ id }) => document.querySelector<HTMLElement>(`#${CSS.escape(id)}`))
    .filter((target): target is HTMLElement => target !== null);
  const root = document.documentElement;
  function jumped(): HTMLElement | undefined {
    const target = targets.find(({ id }) => new URL(`#${id}`, location.href).hash === page.url.hash);
    if (target === undefined) {
      return undefined;
    }
    const top = target.getBoundingClientRect().top - Number.parseFloat(getComputedStyle(root).scrollPaddingTop);
    const { scrollY } = globalThis;
    const goal = Math.min(Math.max(scrollY + top, 0), root.scrollHeight - root.clientHeight);
    if (Math.abs(goal - scrollY) < 1) {
      return target;
    }
    return undefined;
  }
  function spy(): void {
    const line = globalThis.innerHeight / THIRD;
    active = (jumped() ?? targets.findLast((target) => target.getBoundingClientRect().top <= line) ?? targets[0])?.id;
  }
  spy();
  const passive = { passive: true };
  const scroll = on(globalThis, "scroll", spy, passive);
  const resize = on(globalThis, "resize", spy, passive);
  return () => {
    scroll();
    resize();
  };
});
</script>

{#if headings.length > 0}
  <nav class="toc" aria-labelledby="toc-title">
    <p id="toc-title">On This Page</p>
    <ul>
      {#each headings as heading (heading.id)}
        <li>
          <a
            href="#{heading.id}"
            class={["toc-link", { sub: heading.depth === SUBSECTION }]}
            aria-current={current(heading.id)}
            >{heading.text}</a
          >
        </li>
      {/each}
    </ul>
  </nav>
{/if}
