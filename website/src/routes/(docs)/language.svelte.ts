const STORED = "starlightpdf:language";
/** The context key of the page's `Language`. */
export const LANGUAGE = Symbol("language");

/** The code language chosen in any tab group, remembered across pages where the browser stores site data. */
export class Language {
  current: string | null = $state(null);

  restore(): void {
    try {
      this.current = localStorage.getItem(STORED);
    } catch {
      // Site data is blocked: nothing was stored.
    }
  }

  choose(language: string): void {
    this.current = language;
    try {
      localStorage.setItem(STORED, language);
    } catch {
      // Site data is blocked: the choice lasts for this page.
    }
  }
}
