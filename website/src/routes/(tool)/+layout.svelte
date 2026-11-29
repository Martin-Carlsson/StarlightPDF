<script lang="ts">
import "./layout.css";

const { children } = $props();
</script>

<nav class="p-4"><a href="/docs" data-sveltekit-reload>Documentation</a></nav>
{@render children()}
