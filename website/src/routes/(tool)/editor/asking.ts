import type { Session } from "./session.svelte.ts";

/** An attachment that focuses a field once `session` asks for what `id` says. */
export function asking(session: Session, id: string): (element: HTMLElement) => void {
  return (element) => {
    if (session.asked === id) {
      session.asked = null;
      element.focus();
    }
  };
}
