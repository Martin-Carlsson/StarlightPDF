import type { Cut } from "./cut.ts";

/** What the panel is set to, kept while the page is open. */
export const settings: Omit<Cut, "before"> = $state({ every: 1, into: 2, mode: "every", ranges: "" });
