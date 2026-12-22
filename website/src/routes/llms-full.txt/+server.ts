import { llmsFullTxt } from "../(docs)/content.server.ts";

export const prerender = true;

export function GET(): Response {
  return new Response(llmsFullTxt(), { headers: { "content-type": "text/plain; charset=utf-8" } });
}
