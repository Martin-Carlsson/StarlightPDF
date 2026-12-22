import { llmsTxt } from "../(docs)/content.server.ts";

export const prerender = true;

export async function GET(): Promise<Response> {
  return new Response(await llmsTxt(), { headers: { "content-type": "text/plain; charset=utf-8" } });
}
