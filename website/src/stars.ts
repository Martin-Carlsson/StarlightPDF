// The repository's star count, which the deploy job reads from GitHub and passes to the build as PUBLIC_STARS.

const COUNT = /^(?:0|[1-9]\d*)$/u;
// A fixed locale, so every build renders the same text.
const COMPACT = new Intl.NumberFormat("en", { notation: "compact" });
const FULL = new Intl.NumberFormat("en");

/** PUBLIC_STARS as a number; undefined when unset. */
function starCount(value: string | undefined): number | undefined {
  if (value === undefined) {
    return;
  }
  const count = Number(value);
  if (!(COUNT.test(value) && Number.isSafeInteger(count))) {
    throw new Error(`PUBLIC_STARS is ${JSON.stringify(value)}, not a star count`);
  }
  return count;
}

type Result = { readonly value: number | undefined } | { readonly issues: readonly { readonly message: string }[] };

/** A Standard Schema of PUBLIC_STARS, for src/env.ts. */
export const STARS: {
  readonly "~standard": {
    readonly version: 1;
    readonly vendor: string;
    readonly types?: { readonly input: string | undefined; readonly output: number | undefined };
    readonly validate: (value: unknown) => Result;
  };
} = {
  "~standard": {
    version: 1,
    vendor: "starlightpdf",
    validate(value: unknown): Result {
      if (value !== undefined && typeof value !== "string") {
        return { issues: [{ message: "PUBLIC_STARS is not a string" }] };
      }
      try {
        return { value: starCount(value) };
      } catch (error) {
        return { issues: [{ message: String(error) }] };
      }
    },
  },
};

/** The GitHub link's accessible name, and the count as GitHub shows it. */
export interface Stars {
  readonly label: string;
  readonly text: string;
}

export function stars(count: number): Stars {
  return {
    label: `GitHub, ${FULL.format(count)} ${count === 1 ? "star" : "stars"}`,
    text: COMPACT.format(count).replace("K", "k"),
  };
}
