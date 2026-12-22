<script lang="ts">
import { page } from "$app/state";
import { href, navigation } from "../../docs/navigation.ts";

function current(path: string): "page" | undefined {
  if (page.url.pathname === path) {
    return "page";
  }
  return undefined;
}
</script>

{#each navigation as group (group.title)}
  <div class="nav-group">
    <p class="nav-heading">{group.title}</p>
    <ul>
      {#each group.pages as item (item.slug)}
        {const path = $derived(href(item.slug))}
        <li><a class="nav-link" href={path} aria-current={current(path)}>{item.title}</a></li>
      {/each}
    </ul>
  </div>
{/each}
