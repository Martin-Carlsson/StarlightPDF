import { searchIndex } from "../../content.server.ts";

export const prerender = true;

export async function GET(): Promise<Response> {
  return Response.json(await searchIndex());
}
