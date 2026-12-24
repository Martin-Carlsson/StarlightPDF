<script lang="ts">
import { assemble } from "../../desk/build.ts";
import { type DeskFile, type PageRef, partOf } from "../../desk/file.ts";
import { loadLibrary, renderPage, saveDocument } from "../../library.ts";
import { stampAll, type TextOf } from "./stamp.ts";

interface Props {
  file: DeskFile;
  page: PageRef;
  /** Null while there is nothing to draw. */
  textOf: TextOf | null;
}

/** In milliseconds: typing rests. */
const REST = 150;
/** The longer side in CSS pixels. */
const FIT = 220;

const { file, page, textOf }: Props = $props();
let url: string | null = $state(null);
let drawnOnce = false;

/** The page alone, so that a large file is read once. */
const alone = $derived.by(() => {
  const copied = copy(file, page);
  // `draw` says so, if it still waits for it.
  copied.catch(() => undefined);
  return copied;
});

async function copy(from: DeskFile, one: PageRef): Promise<Blob> {
  const pdf = await assemble(partOf(from, [one]));
  try {
    return await saveDocument(pdf, null, { cipher: "Unencrypted" });
  } finally {
    await pdf.close();
  }
}

async function draw(made: Promise<Blob>, one: PageRef, text: TextOf | null): Promise<Blob> {
  const { Document, Source } = await loadLibrary();
  const pdf = await Document.open(await Source.fromBlob(await made), null, { strict: false });
  try {
    if (text !== null) {
      await stampAll(pdf, [one], text);
    }
    return await renderPage(await pdf.page({ index: 0 }), { fit: Math.ceil(FIT * devicePixelRatio) });
  } finally {
    await pdf.close();
  }
}

$effect(() => {
  const [made, one, text] = [alone, page, textOf];
  let current = true;
  const timer = setTimeout(
    () => {
      draw(made, one, text)
        .then((image) => {
          if (current) {
            url = URL.createObjectURL(image);
          }
        })
        // A page that is not shown can be changed all the same.
        .catch(() => {
          if (current) {
            url = null;
          }
        });
    },
    drawnOnce ? REST : 0,
  );
  drawnOnce = true;
  return () => {
    current = false;
    clearTimeout(timer);
  };
});

$effect(() => {
  const shown = url;
  return () => {
    if (shown !== null) {
      URL.revokeObjectURL(shown);
    }
  };
});
</script>

<div class="preview">
  {#if url !== null}
    <img src={url} alt="Preview">
  {/if}
</div>

<style>
.preview {
  display: grid;
  place-items: center;
  height: 11rem;

  & img {
    max-width: 100%;
    max-height: 11rem;
    background: #fff;
    box-shadow: 0 0 0 1px var(--seam);
  }
}
</style>
