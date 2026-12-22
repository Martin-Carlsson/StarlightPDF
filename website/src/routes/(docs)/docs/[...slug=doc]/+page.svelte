<script lang="ts">
import { announce, prepareAnnouncements } from "@ui-sdk/core";
import { getContext } from "svelte";
import { on } from "svelte/events";
import CodeTabs from "../../CodeTabs.svelte";
import { LANGUAGE, type Language } from "../../language.svelte.ts";
import Toc from "../../Toc.svelte";

const { data } = $props();
const language = getContext<Language>(LANGUAGE);
const COPIED_FOR = 2000;

function copy(button: Element, code: string): void {
  navigator.clipboard.writeText(code).then(
    () => {
      button.setAttribute("data-copied", "");
      button.setAttribute("aria-label", "Copied");
      announce("Copied");
      setTimeout(() => {
        button.removeAttribute("data-copied");
        button.setAttribute("aria-label", "Copy code");
      }, COPIED_FOR);
    },
    () => undefined,
  );
}

function click(event: MouseEvent): void {
  if (!(event.target instanceof Element)) {
    return;
  }
  const button = event.target.closest("button[data-copy]");
  const code = button?.parentElement?.querySelector("code")?.textContent;
  if (button !== null && typeof code === "string") {
    copy(button, code);
  }
}

// The code blocks come as HTML, so one listener serves every copy button. They show only where the clipboard
// exists: in a secure context, with JavaScript.
function copyButtons(article: HTMLElement): () => void {
  if (globalThis.isSecureContext && "clipboard" in navigator) {
    article.setAttribute("data-clipboard", "");
    prepareAnnouncements(document);
  }
  return on(article, "click", click);
}
</script>

<svelte:head>
  <title>{data.title} · StarlightPDF</title>
  <meta name="description" content={data.description}>
</svelte:head>

<div class="page">
  <div class="column">
    <article class="prose" {@attach copyButtons}>
      <h1>{data.title}</h1>
      <p class="lead">{@html data.lead}</p>
      {#each data.blocks as block (block.key)}
        {#if block.kind === "tabs"}
          <CodeTabs fences={block.fences} />
        {:else}
          {@html block.html}
        {/if}
      {/each}
    </article>
    <nav class="pager" aria-label="Previous and next page">
      {#if data.previous}
        <a class="pager-link previous" href={language.href(data.previous.href)} rel="prev"
          ><span class="pager-label">Previous</span>{data.previous.title}</a
        >
      {/if}
      {#if data.next}
        <a class="pager-link next" href={language.href(data.next.href)} rel="next"
          ><span class="pager-label">Next</span>{data.next.title}</a
        >
      {/if}
    </nav>
    <footer class="site-footer">
      Source on <a class="footer-link" href="https://github.com/Martin-Carlsson/StarlightPDF">GitHub</a>.
    </footer>
  </div>
  <aside class="aside" aria-label="Table of contents"><Toc headings={data.headings} /></aside>
</div>
