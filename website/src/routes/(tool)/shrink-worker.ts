// Shrinks an image in a worker: on a busy page's own thread Chrome takes seconds for each.
export interface Wanted {
  readonly fit: number;
  readonly image: Blob;
}

export type Made = { readonly error: unknown } | { readonly preview: Blob };

async function shrink({ fit, image }: Wanted): Promise<Blob> {
  const bitmap = await createImageBitmap(image);
  const scale = Math.min(1, fit / Math.max(bitmap.width, bitmap.height));
  const canvas = new OffscreenCanvas(Math.ceil(bitmap.width * scale), Math.ceil(bitmap.height * scale));
  const context = canvas.getContext("2d");
  if (context) {
    context.imageSmoothingQuality = "high";
    context.drawImage(bitmap, 0, 0, canvas.width, canvas.height);
  }
  return await canvas.convertToBlob();
}

addEventListener("message", ({ data }: MessageEvent<Wanted>) => {
  shrink(data).then(
    (preview) => postMessage({ preview } satisfies Made),
    (error: unknown) => postMessage({ error } satisfies Made),
  );
});
