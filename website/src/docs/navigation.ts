export interface NavPage {
  /** The file `src/docs/<slug>.md`; `index` is `/docs`. */
  readonly slug: string;
  /** The page's `# H1`. */
  readonly title: string;
}

export interface NavGroup {
  readonly title: string;
  readonly pages: readonly NavPage[];
}

export const navigation: readonly NavGroup[] = [
  {
    title: "Get Started",
    pages: [
      { slug: "index", title: "Introduction" },
      { slug: "installation", title: "Installation" },
      { slug: "quick-start", title: "Quick start" },
    ],
  },
  {
    title: "Concepts",
    pages: [
      { slug: "concepts/api-model", title: "API model" },
      { slug: "concepts/documents", title: "Documents" },
      { slug: "concepts/coordinates", title: "Coordinates and units" },
      { slug: "concepts/errors", title: "Errors and warnings" },
      { slug: "concepts/resource-limits", title: "Resource limits" },
      { slug: "concepts/long-operations", title: "Progress and cancellation" },
    ],
  },
  {
    title: "Features",
    pages: [
      { slug: "features/sources", title: "Sources" },
      { slug: "features/sinks", title: "Sinks" },
      { slug: "features/open", title: "Open" },
      { slug: "features/create", title: "Create" },
      { slug: "features/save", title: "Save" },
      { slug: "features/pages", title: "Pages" },
      { slug: "features/arrange", title: "Combine and split" },
      { slug: "features/render", title: "Render" },
      { slug: "features/redaction", title: "Redaction" },
      { slug: "features/annotations", title: "Annotations" },
      { slug: "features/text", title: "Text" },
      { slug: "features/images", title: "Images" },
      { slug: "features/drawing", title: "Shapes and text" },
      { slug: "features/metadata", title: "Metadata" },
      { slug: "features/bookmarks", title: "Bookmarks" },
      { slug: "features/encryption", title: "Encryption" },
      { slug: "features/signatures", title: "Signatures" },
      { slug: "features/objects", title: "Objects" },
      { slug: "features/library", title: "Library information" },
    ],
  },
  {
    title: "Languages",
    pages: [
      { slug: "languages/rust", title: "Rust" },
      { slug: "languages/javascript", title: "JavaScript" },
      { slug: "languages/python", title: "Python" },
    ],
  },
  {
    title: "Reference",
    pages: [
      { slug: "reference/error-codes", title: "Error codes" },
      { slug: "reference/types", title: "Types" },
      { slug: "reference/unimplemented", title: "Not yet implemented" },
    ],
  },
];

/** Every page, in order. */
export const pages: readonly NavPage[] = navigation.flatMap((group) => group.pages);

/** The page's route parameter: empty for `index`. */
export function param(slug: string): string {
  if (slug === "index") {
    return "";
  }
  return slug;
}

/** The slug of the page whose route parameter is `value`. */
export function slugOf(value: string): string {
  if (value === "") {
    return "index";
  }
  return value;
}

/** The page's path: `/docs` for `index`, else `/docs/<slug>`. */
export function href(slug: string): string {
  return ["/docs", param(slug)].filter((part) => part !== "").join("/");
}
