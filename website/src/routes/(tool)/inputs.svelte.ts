import type { Source } from "starlightpdf";

export class ImageInput {
  readonly file: File;
  readonly id = crypto.randomUUID();
  readonly kind = "image";

  constructor(file: File) {
    this.file = file;
  }

  get name(): string {
    return this.file.name;
  }
}

export class PdfInput {
  encrypted: boolean = $state(false);
  readonly file: File;
  readonly id = crypto.randomUUID();
  readonly kind = "pdf";
  /** Null while its password is unknown. */
  pages: number | null = $state(null);
  password: string | undefined;
  readonly source: Source;

  constructor(file: File, source: Source) {
    this.file = file;
    this.source = source;
  }

  get locked(): boolean {
    return this.pages === null;
  }

  get name(): string {
    return this.file.name;
  }
}

export type Input = ImageInput | PdfInput;
