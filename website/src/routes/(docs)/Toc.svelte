<script lang="ts">
import { on } from "svelte/events";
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

// The section in view is the last heading above the top third of the viewport; after a jump, the heading jumped to,
// until the reader scrolls.
$effect(() => {
  const targets = headings
    .map(({ id }) => document.querySelector<HTMLElement>(`#${CSS.escape(id)}`))
    .filter((target): target is HTMLElement => target !== null);
  let jumped: string | null = null;
  function spy(): void {
    const line = globalThis.innerHeight / THIRD;
    active =
      jumped ?? targets.findLast((target) => target.getBoundingClientRect().top <= line)?.id ?? targets[0]?.id ?? null;
  }
  function jump(hash: string): void {
    const id = targets.find((target) => new URL(`#${target.id}`, location.href).hash === hash)?.id;
    if (id !== undefined) {
      jumped = id;
      active = id;
    }
  }
  function click(event: MouseEvent): void {
    if (!(event.target instanceof Element)) {
      return;
    }
    const link = event.target.closest("a");
    if (link?.pathname === location.pathname) {
      jump(link.hash);
    }
  }
  function release(): void {
    jumped = null;
  }
  jump(location.hash);
  spy();
  const passive = { passive: true };
  const off = [
    on(globalThis, "scroll", spy, passive),
    on(globalThis, "resize", spy, passive),
    on(document, "click", click),
    on(globalThis, "hashchange", () => jump(location.hash)),
    ...(["wheel", "touchstart", "keydown", "pointerdown"] as const).map((type) =>
      on(globalThis, type, release, passive),
    ),
  ];
  return () => {
    for (const remove of off) {
      remove();
    }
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
