export interface Heading {
  readonly depth: 2 | 3;
  readonly id: string;
  readonly text: string;
}

export interface Fence {
  readonly lang: string;
  readonly label: string;
  /** The code block: highlighted, with its copy button. */
  readonly html: string;
}

/** Root blocks; adjacent fences of distinct languages form one tab group. */
export type Block =
  | { readonly key: number; readonly kind: "html"; readonly html: string }
  | { readonly key: number; readonly kind: "tabs"; readonly fences: readonly Fence[] };

export interface Rendered {
  readonly title: string;
  /** The first paragraph, as text and as HTML. */
  readonly description: string;
  readonly lead: string;
  readonly blocks: readonly Block[];
  readonly headings: readonly Heading[];
}

export interface Link {
  readonly href: string;
  readonly title: string;
}

export interface DocPage extends Rendered {
  readonly previous: Link | null;
  readonly next: Link | null;
}

export interface SearchEntry {
  readonly href: string;
  readonly title: string;
  readonly headings: readonly { readonly id: string; readonly text: string }[];
}
