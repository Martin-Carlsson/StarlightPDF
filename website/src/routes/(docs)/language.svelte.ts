const STORED = "starlightpdf:language";
const PARAMETER = "lang";
/** Each fence language by its name in the URL. */
const NAMES: ReadonlyMap<string, string> = new Map([
  ["javascript", "ts"],
  ["python", "python"],
  ["rust", "rust"],
]);
/** The context key of the page's `Language`. */
export const LANGUAGE = Symbol("language");

/** The code language chosen in any tab group, remembered across pages where the browser stores site data. */
export class Language {
  /** The language chosen in this tab, by a tab or the URL; URLs then name it. */
  chosen: string | null = $state(null);
  #stored: string | null = $state(null);
  readonly current: string | null = $derived(this.chosen ?? this.#stored);
  readonly #name: string | undefined = $derived([...NAMES].find(([, language]) => language === this.chosen)?.[0]);
  readonly #replace: (url: URL) => void;

  /** `replace` puts a URL in the address bar in place of the current one. */
  constructor(replace: (url: URL) => void) {
    this.#replace = replace;
  }

  /** Chooses the language `url` names, else takes the stored one. */
  restore(url: { readonly searchParams: Pick<URLSearchParams, "get"> }): void {
    const named = NAMES.get(url.searchParams.get(PARAMETER) ?? "");
    if (named !== undefined) {
      this.choose(named);
      return;
    }
    try {
      this.#stored = localStorage.getItem(STORED);
    } catch {
      // Site data is blocked: nothing was stored.
    }
  }

  choose(language: string): void {
    this.chosen = language;
    try {
      localStorage.setItem(STORED, language);
    } catch {
      // Site data is blocked: the choice lasts for this page.
    }
    this.carry();
  }

  /** Names the chosen language in the address bar, if it does not yet. */
  carry(): void {
    // `page.url` misses a shallow change and `page.shallow.url` a later fragment; the address bar has both.
    const url = new URL(location.href);
    if (this.#name !== undefined && url.searchParams.get(PARAMETER) !== this.#name) {
      url.searchParams.set(PARAMETER, this.#name);
      this.#replace(url);
    }
  }

  /** The site path `path`, naming the chosen language. */
  href(path: string): string {
    if (this.#name === undefined) {
      return path;
    }
    const url = new URL(path, location.href);
    url.searchParams.set(PARAMETER, this.#name);
    return `${url.pathname}${url.search}${url.hash}`;
  }
}
