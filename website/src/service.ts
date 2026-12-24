/** What `worker`, the site's service worker (service-worker/), answers to `message`. */
export async function ask<Answer>(worker: ServiceWorker, message: unknown): Promise<Answer> {
  const { port1, port2 } = new MessageChannel();
  const answer = Promise.withResolvers<Answer>();
  port1.addEventListener("message", ({ data }: MessageEvent<Answer>) => answer.resolve(data), { once: true });
  port1.start();
  worker.postMessage(message, [port2]);
  return await answer.promise;
}
