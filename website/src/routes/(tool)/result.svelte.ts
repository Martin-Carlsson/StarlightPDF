export interface Made {
  /** The size in bytes of what it was made from, for tools that shrink it. */
  readonly before?: number;
  /** What opens it, if that takes one. */
  readonly password?: string | undefined;
}

/** A file a tool made. */
export class Result {
  readonly before: number | undefined;
  readonly blob: Blob;
  readonly id = crypto.randomUUID();
  readonly kind = "result";
  readonly name: string;
  /** Of a PDF, null until read. */
  pages: number | null = $state(null);
  readonly password: string | undefined;

  constructor(name: string, blob: Blob, { before, password }: Made = {}) {
    this.before = before;
    this.blob = blob;
    this.name = name;
    this.password = password;
  }
}
