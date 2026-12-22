<script lang="ts">
import type { Heading } from "./types.ts";

interface Props {
  headings: readonly Heading[];
}

const { headings }: Props = $props();
const THIRD = 3;
const SUBSECTION = 3;
let active: string | null = $state(null);

function current(id: string): "location" | undefined {
  if (active === id) {
    return "location";
  }
  return undefined;
}

// The section in view is the last heading above the top third of the viewport.
$effect(() => {
  const targets = headings
    .map(({ id }) => document.querySelector<HTMLElement>(`#${CSS.escape(id)}`))
    .filter((target): target is HTMLElement => target !== null);
  function spy(): void {
    const line = window.innerHeight / THIRD;
    active = targets.findLast((target) => target.getBoundingClientRect().top <= line)?.id ?? targets[0]?.id ?? null;
  }
  spy();
  window.addEventListener("scroll", spy, { passive: true });
  window.addEventListener("resize", spy, { passive: true });
  return () => {
    window.removeEventListener("scroll", spy);
    window.removeEventListener("resize", spy);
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
