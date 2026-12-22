import { STARS } from "./stars.ts";

// SvelteKit's environment variables; an object of the shape defineEnvVars checks, which it would return unchanged.
export const variables = {
  PUBLIC_STARS: {
    description: "The repository's star count, set by the deploy job; unset, the GitHub link shows none.",
    public: true,
    schema: STARS,
    static: true,
  },
};
