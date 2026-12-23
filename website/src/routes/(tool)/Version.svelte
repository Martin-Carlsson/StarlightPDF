<script lang="ts">
const starlightpdf = await import("starlightpdf");
// For the site's tests.
Object.assign(globalThis, { starlightpdf });
</script>

Version {await starlightpdf.libraryVersion()}
