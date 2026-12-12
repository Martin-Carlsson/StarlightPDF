// The package's API as the tests load it: its own types, and its module's shape.

export type * from "../lib/index.ts";

/** The module `starlightpdf` and `starlightpdf/without-rendering` export. */
export type Api = typeof import("../lib/index.ts");
