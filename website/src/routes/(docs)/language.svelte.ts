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

  /** Chooses the language `url` names, else takes the stored one. */
  restore(url: URL): void {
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
  }

  /** `url` naming the chosen language, or null when it does or none is chosen. */
  named(url: URL): URL | null {
    const name = [...NAMES].find(([, language]) => language === this.chosen)?.[0];
    if (name === undefined || url.searchParams.get(PARAMETER) === name) {
      return null;
    }
    const next = new URL(url);
    next.searchParams.set(PARAMETER, name);
    return next;
  }
}
