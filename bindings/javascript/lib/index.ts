// StarlightPDF: the core in this thread, or on a page's main thread in a worker this package starts
// (.architecture-decisions/long-operations.md).
import type { Name, Signatures } from "./core.js";
import { type Callback, remote } from "./table.js";

/** The core's `ErrorCode` names; a later version may add more. */
export type ErrorCode =
  | "BudgetExceeded"
  | "Busy"
  | "Cancelled"
  | "CapabilityMissing"
  | "DocumentClosed"
  | "IncrementalRefused"
  | "InvalidArgument"
  | "InvalidHeader"
  | "InvalidPassword"
  | "Io"
  | "LimitExceeded"
  | "LossRefused"
  | "Malformed"
  | "NotImplemented"
  | "NotSeekable"
  | "SignaturesWouldBreak"
  | "StaleHandle"
  | "Unsupported";

/** Every failure; `null` when unknown. */
export class PdfError extends Error {
  /** An `ErrorCode` name, or one a later core adds. */
  readonly code: ErrorCode | (string & {});
  readonly ioCause: string | null;
  readonly number: number;
  readonly objectNumber: number | null;
  readonly offset: number | null;
  readonly operation: string;

  constructor(
    details: Pick<PdfError, "code" | "ioCause" | "message" | "number" | "objectNumber" | "offset" | "operation">,
  ) {
    super(details.message);
    this.code = details.code;
    this.ioCause = details.ioCause;
    this.number = details.number;
    this.objectNumber = details.objectNumber;
    this.offset = details.offset;
    this.operation = details.operation;
  }

  override toString(): string {
    return `${this.operation}: ${this.message}`;
  }
}

/** A failure's details as the core gives them. */
interface Details extends Omit<PdfError, "offset" | "toString" | keyof Error> {
  readonly message: string;
  readonly offset: bigint | null;
}

/** Whether `reason` is the core's details of a failure. */
function isDetails(reason: unknown): reason is Details {
  return typeof reason === "object" && reason !== null && !(reason instanceof Error) && "code" in reason;
}

/** The package's worker, or why it failed; once it failed, every call rejects. */
let worker: Worker | string | undefined;
/** A call the worker has yet to answer: takes its answer, or rejects given why the worker failed. */
interface Waiting {
  readonly answer: (event: MessageEvent) => void;
  readonly reject: (why: string) => void;
}
/** Each call the worker has yet to answer, by id. */
const pending = new Map<number, Waiting>();
let calls = 0;

/** `name`'s failure as the core's `Io` because the package failed `why`. */
function unloaded<K extends Name>(name: K, arg: Signatures[K][0], why: string): PdfError {
  const operations: Record<Name, string> = {
    addAnnotation: "Page.addAnnotation",
    addBookmark: "Document.addBookmark",
    addFont: "Document.addFont",
    annotationInfo: "Annotation.info",
    annotations: "Page.annotations",
    appendSink: "Sink.fromAppend",
    applyRedactions: "Document.applyRedactions",
    blocks: "Page.blocks",
    bookmarkInfo: "Bookmark.info",
    bookmarks: "Document.bookmarks",
    boundary: "Page.boundary",
    capabilities: "capabilities",
    catalog: "Document.catalog",
    children: "Bookmark.children",
    close: "Document.close",
    convertTo: "Document.convertTo",
    create: "Document.create",
    deleteAnnotation: "Annotation.delete",
    deleteField: "Field.delete",
    drawImage: "Page.drawImage",
    drawPath: "Page.drawPath",
    drawText: "Page.drawText",
    droppedWarnings: "Document.droppedWarnings",
    editText: "Page.editText",
    encryption: "Document.encryption",
    fieldInfo: "Field.info",
    fields: "Document.fields",
    finalize: "PendingSignature.finalize",
    fontInfo: "Font.info",
    free: "free",
    hasChanges: "Document.hasChanges",
    headerVersion: "headerVersion",
    imageFrames: "imageFrames",
    impose: "Document.impose",
    infoDictionary: "Document.infoDictionary",
    insertBlankPage: "Document.insertBlankPage",
    insertPages: "Document.insertPages",
    libraryVersion: "libraryVersion",
    nextAnnotation: "Annotations.next",
    nextBlock: "Blocks.next",
    nextBookmark: "Bookmarks.next",
    nextField: "Fields.next",
    nextHit: "Hits.next",
    nextImageFrame: "ImageFrames.next",
    nextPart: "Documents.next",
    nextSignature: "Signatures.next",
    nextSpan: "TextSpans.next",
    nextWarning: "Deviations.next",
    object: "Document.object",
    open: "Document.open",
    page: "Document.page",
    pageCount: "Document.pageCount",
    pageId: "Page.id",
    policy: "ResourcePolicy.create",
    prepareSignature: "Document.prepareSignature",
    render: "Page.render",
    replaceText: "Document.replaceText",
    rotateBy: "Page.rotateBy",
    rotation: "Page.rotation",
    save: "Document.save",
    scaleBy: "Page.scaleBy",
    search: "Document.search",
    setAnnotationInfo: "Annotation.setInfo",
    setBoundary: "Page.setBoundary",
    setInfoDictionary: "Document.setInfoDictionary",
    setRotation: "Page.setRotation",
    setValue: "Field.setValue",
    signatureInfo: "Signature.info",
    signatures: "Document.signatures",
    sink: "Sink.inMemory",
    size: "Page.size",
    source: arg instanceof Blob ? "Source.fromBlob" : "Source.fromBytes",
    split: "Document.split",
    stamp: "Document.stamp",
    streamData: "Document.streamData",
    takeBytes: "Sink.takeBytes",
    text: "Page.text",
    toSign: "PendingSignature.toSign",
    unsupported: typeof arg === "object" && "operation" in arg ? arg.operation : "",
    userSpaceMatrix: "Page.userSpaceMatrix",
    verify: "Signature.verify",
    version: "Document.version",
    warnings: "Document.warnings",
  };
  return new PdfError({
    code: "Io",
    ioCause: "Other",
    message: why,
    number: 10, // The core's `ErrorCode::Io`.
    objectNumber: null,
    offset: null,
    operation: operations[name],
  });
}

/** `fn` as the core takes it, and what posting it moves (.architecture-decisions/long-operations.md). */
async function passed<A extends unknown[]>(
  fn: (...args: A) => boolean,
  thrown: unknown[],
  operation: string,
): Promise<[Callback<A>, Transferable[]]> {
  const guarded = (...args: A): boolean => {
    try {
      return fn(...args);
    } catch (error) {
      thrown.push(error);
      throw error;
    }
  };
  if (typeof window === "undefined") {
    return [guarded, []];
  }
  await isolated(operation);
  const made = remote(guarded);
  return [made, [made.port]];
}

/** Fails `operation` `Unsupported` on a page's main thread without cross-origin isolation, which callbacks need. */
async function isolated(operation: string): Promise<void> {
  if (typeof window !== "undefined" && !crossOriginIsolated) {
    await call("unsupported", {
      message: "a callback on a page's main thread needs cross-origin isolation",
      operation,
    });
  }
}

/** What `result` gives, or if it fails, the first of `thrown` or its error. */
async function rethrown<T>(thrown: unknown[], result: Promise<T>): Promise<T> {
  try {
    return await result;
  } catch (error) {
    throw thrown.length > 0 ? thrown[0] : error;
  }
}

/** Starts the worker, or why it failed; if it fails later, rejects every pending call. */
function start(): Worker | string {
  let started: Worker;
  try {
    started = new Worker(new URL("worker.js", import.meta.url), { type: "module" });
  } catch (error) {
    return `the StarlightPDF worker failed to start: ${String(error)}`;
  }
  started.addEventListener("message", (event: MessageEvent<{ id: number }>) => {
    const { id } = event.data;
    const waiting = pending.get(id);
    pending.delete(id);
    waiting?.answer(event);
  });
  started.addEventListener("error", () => {
    started.terminate();
    const why = "the StarlightPDF worker failed";
    worker = why;
    for (const { reject } of pending.values()) {
      reject(why);
    }
    pending.clear();
  });
  return started;
}

/** Runs `name` on `arg` in the core, moving `transfer` to a worker; every failure rejects with `PdfError`. */
async function call<K extends Name>(
  name: K,
  arg: Signatures[K][0],
  transfer: readonly Transferable[] = [],
): Promise<Signatures[K][1]> {
  try {
    if (typeof window === "undefined") {
      const core = await import("./core.js").catch((error: unknown) => {
        throw unloaded(name, arg, `the StarlightPDF WebAssembly failed to load: ${String(error)}`);
      });
      return core.perform(name, arg);
    }
    worker ??= start();
    if (typeof worker === "string") {
      throw unloaded(name, arg, worker);
    }
    type Reply = { ok: Signatures[K][1] } | { error: unknown } | { unloaded: string };
    const reply = Promise.withResolvers<Reply>();
    calls += 1;
    const id = calls;
    // No port per call: Safari goes through every port not yet collected for each message on one.
    worker.postMessage({ arg, id, name }, [...transfer]);
    // After posting, so a failed post leaves nothing pending; the worker's events come later.
    pending.set(id, {
      answer: (event: MessageEvent<Reply>) => {
        reply.resolve(event.data);
      },
      reject: (why) => {
        reply.reject(unloaded(name, arg, why));
      },
    });
    const replied = await reply.promise;
    if ("unloaded" in replied) {
      throw unloaded(name, arg, replied.unloaded);
    }
    if ("error" in replied) {
      throw replied.error;
    }
    return replied.ok;
  } catch (error) {
    throw isDetails(error)
      ? new PdfError({ ...error, offset: error.offset === null ? null : Number(error.offset) })
      : error;
  }
}

/** Each object's handle in the core. */
const handles = new WeakMap<object, number>();
/** Frees an object's handle once the object is collected. */
const collected = new FinalizationRegistry<number>((handle) => {
  // A failed worker holds nothing, and its call rejects.
  void call("free", handle).catch(() => undefined);
});

/** `made`, holding `handle`. */
function hold<T extends object>(made: T, handle: number): T {
  handles.set(made, handle);
  collected.register(made, handle, made);
  return made;
}

/** Frees the handle `made` holds now, not when collected. */
async function release(made: object): Promise<void> {
  const handle = handles.get(made);
  if (handle !== undefined) {
    handles.delete(made);
    collected.unregister(made);
    await call("free", handle).catch(() => undefined);
  }
}

/**
 * A cursor's items; each iteration owns a core cursor, released when it ends, else when collected. The first takes
 * one started now, so it lists what is there now; each later one starts its own. A start's failure rejects its
 * iteration's first `next`, never unhandled.
 */
function cursor<F, T>(
  owner: object,
  start: () => Promise<number>,
  next: (handle: number) => Promise<F | null>,
  item: (found: F) => T,
): AsyncIterable<T> {
  const begin = async (): Promise<{ held: object; owner: object } | { error: unknown }> =>
    start().then(
      (handle) => ({ held: hold({}, handle), owner }),
      (error: unknown) => ({ error }),
    );
  let first: ReturnType<typeof begin> | null = begin();
  return {
    async *[Symbol.asyncIterator](): AsyncGenerator<T> {
      // Claimed before awaiting, so two iterations never share one.
      const claimed = first ?? begin();
      first = null;
      const made = await claimed;
      if ("error" in made) {
        throw made.error;
      }
      try {
        for (;;) {
          const found = await next(handles.get(made.held) ?? 0);
          if (found === null) {
            return;
          }
          yield item(found);
        }
      } finally {
        await release(made.held);
      }
    },
  };
}

/** Input with a size and reads at an offset. */
export class Source {
  private constructor() {}

  /** A source over a Blob, read a part at a time; in a browser, else `Unsupported`. */
  static async fromBlob(blob: Blob): Promise<Source> {
    // Only a browser worker reads a Blob synchronously; on a page's main thread, the package's worker does.
    if (typeof window === "undefined" && !("FileReaderSync" in globalThis)) {
      return call("unsupported", {
        message: "a Blob is read synchronously only in a browser worker",
        operation: "Source.fromBlob",
      });
    }
    return hold(new Source(), await call("source", blob));
  }

  /**
   * A source over `bytes`, not copied, so they must stay unchanged while it or a document opened from it lives;
   * on a page's main thread, copied once to the package's worker.
   */
  static async fromBytes(bytes: Uint8Array): Promise<Source> {
    if (typeof window === "undefined") {
      return hold(new Source(), await call("source", bytes));
    }
    // Of the view only: posting `bytes` would copy its whole buffer.
    const copy = bytes.slice();
    return hold(new Source(), await call("source", copy, [copy.buffer]));
  }
}

/** Limits for `ResourcePolicy.create`; unset means a safe library default. */
export interface ResourcePolicyOptions {
  /** Bytes each document may keep between calls to save rereading. */
  readonly cacheLimit?: number;
  /** Bytes one stream may decode to. */
  readonly decodedLimit?: number;
  /** How deep objects may nest. */
  readonly depthLimit?: number;
  /** Bytes of work its documents may hold together. */
  readonly memoryBudget?: number;
  /** Objects per document. */
  readonly objectLimit?: number;
  /** Warnings recorded per document. */
  readonly warningLimit?: number;
}

/** Limits shared by the documents opened with it. */
export class ResourcePolicy {
  private constructor() {}

  /** A policy with these limits. */
  static async create(options: ResourcePolicyOptions): Promise<ResourcePolicy> {
    return hold(new ResourcePolicy(), await call("policy", options));
  }
}

/** Options for `Document.open`. */
export interface OpenOptions {
  /** The names of `cmaps`, one each; a name given twice: the last. */
  readonly cmapNames?: readonly string[];
  /** Predefined CMap files, which text in a font naming one needs; Identity-H and Identity-V are built in. */
  readonly cmaps?: readonly Source[];
  /** The user or owner password; unset is the empty one. */
  readonly password?: string;
  /** Fail with `Malformed` on any deviation instead of tolerating it. */
  readonly strict?: boolean;
}

/** Options for `Document.create`. */
export interface CreateOptions {
  /** As `OpenOptions.cmapNames`. */
  readonly cmapNames?: readonly string[];
  /** As `OpenOptions.cmaps`. */
  readonly cmaps?: readonly Source[];
  /** The PDF version, `[major, minor]`; unset 2.0. */
  readonly version?: readonly [number, number];
}

/** Each append sink's callback. */
const appending = new WeakMap<Sink, (chunk: Uint8Array) => boolean>();

/**
 * Runs `operation` on `sink`'s handle; an append sink gets a core sink of its own for it, so operations sharing it
 * never take each other's errors; what its callback throws goes to `thrown`.
 */
async function writing<T>(sink: Sink, thrown: unknown[], operation: (handle: number) => Promise<T>): Promise<T> {
  const append = appending.get(sink);
  if (append === undefined) {
    return operation(handles.get(sink) ?? 0);
  }
  const [made, transfer] = await passed(append, thrown, "Sink.fromAppend");
  const own = hold({}, await call("appendSink", made, transfer));
  try {
    return await operation(handles.get(own) ?? 0);
  } finally {
    await release(own);
  }
}

/** Output that only appends. */
export class Sink {
  private constructor() {}

  /**
   * A sink over `append`, called on this thread with a copy of each chunk as it is written; the operation writing to it
   * rethrows what it throws. On a page's main thread, needs cross-origin isolation.
   */
  static async fromAppend(append: (chunk: Uint8Array) => void): Promise<Sink> {
    await isolated("Sink.fromAppend");
    const sink = new Sink();
    appending.set(sink, (chunk) => {
      append(chunk);
      return true;
    });
    return sink;
  }

  /** A sink that holds its bytes in memory, for `takeBytes`. */
  static async inMemory(): Promise<Sink> {
    return hold(new Sink(), await call("sink", undefined));
  }

  /** Takes the bytes appended so far, leaving the sink empty; copies them once out of WebAssembly memory. */
  async takeBytes(): Promise<Uint8Array> {
    // An append sink's fails as the core's does.
    return writing(this, [], async (handle) => call("takeBytes", handle));
  }
}

/** An indirect object's number and generation. */
export interface ObjectId {
  readonly generation: number;
  readonly number: number;
}

/** A rectangle in default user space, y up. */
export interface Rect {
  readonly height: number;
  readonly width: number;
  readonly x: number;
  readonly y: number;
}

/** A page's size in points. */
export interface Size {
  readonly height: number;
  readonly width: number;
}

/** An affine transform: x' = m11·x + m21·y + dx, y' = m12·x + m22·y + dy. */
export interface Matrix {
  readonly dx: number;
  readonly dy: number;
  readonly m11: number;
  readonly m12: number;
  readonly m21: number;
  readonly m22: number;
}

/** A block's unit. */
export type BlockUnit = "Character" | "Column" | "Line" | "Paragraph" | "Word";

/** A page boundary (ISO 32000-2:2020, 14.11.2). */
export type Boundary = "Art" | "Bleed" | "Crop" | "Media" | "Trim";

/** Horizontal text alignment. */
export type Align = "Center" | "End" | "Justify" | "Start";

/** Where on the page a stamp sits. */
export type Anchor =
  "Bottom" | "BottomLeft" | "BottomRight" | "Center" | "Left" | "Right" | "Top" | "TopLeft" | "TopRight";

/** An annotation's kind (ISO 32000-2:2020, 12.5.6.1). */
export type AnnotationKind =
  | "Ellipse"
  | "FileAttachment"
  | "FreeText"
  | "Highlight"
  | "Ink"
  | "Line"
  | "Link"
  | "Media"
  | "Model3d"
  | "Note"
  | "Other"
  | "Polygon"
  | "Polyline"
  | "Popup"
  | "Rectangle"
  | "Redact"
  | "RubberStamp"
  | "Squiggly"
  | "Strikeout"
  | "Underline"
  | "Widget";

/** How a line ends at its last point (ISO 32000-2:2020, 12.5.6.7). */
export type LineEnding = "ClosedArrow" | "OpenArrow" | "Plain";

/** A blend mode (ISO 32000-2:2020, 11.3.5). */
export type BlendMode =
  | "Color"
  | "ColorBurn"
  | "ColorDodge"
  | "Darken"
  | "Difference"
  | "Exclusion"
  | "HardLight"
  | "Hue"
  | "Lighten"
  | "Luminosity"
  | "Multiply"
  | "Normal"
  | "Overlay"
  | "Saturation"
  | "Screen"
  | "SoftLight";

/** A part a module may include. */
export type Capability = "Conversion" | "Ocr" | "Printing" | "Rendering" | "Signing";

/** What changed after signing. */
export type ChangeStatus = "Allowed" | "Disallowed" | "Unchanged";

/** A form field's kind (ISO 32000-2:2020, 12.7.4.1). */
export type FieldKind = "Button" | "Checkbox" | "Dropdown" | "List" | "Radio" | "Signature" | "Text";

/** An encryption algorithm. */
export type Cipher = "Aes128" | "Aes256" | "Rc4" | "Unencrypted";

/** A colour space. */
export type ColorSpace = "Cmyk" | "Gray" | "Rgb";

/** A digest algorithm; `Sha1` is only read. */
export type Digest = "Sha1" | "Sha256" | "Sha384" | "Sha512";

/** Which areas a fill paints (ISO 32000-2:2020, 8.5.3.3). */
export type FillRule = "EvenOdd" | "NonZero";

/** A font's kind (ISO 32000-2:2020, 9.5). */
export type FontKind = "TrueType" | "Type0" | "Type1" | "Type3";

/** An image file format. */
export type ImageFormat =
  | "Arw"
  | "Avif"
  | "Bmp"
  | "Ccitt"
  | "Cr2"
  | "Cr3"
  | "Dds"
  | "Dicom"
  | "Dng"
  | "Dpx"
  | "Emf"
  | "Eps"
  | "Gif"
  | "Hdr"
  | "Heif"
  | "Ico"
  | "Jbig2"
  | "Jpeg"
  | "Jpeg2000"
  | "JpegXl"
  | "Nef"
  | "OpenExr"
  | "Orf"
  | "Pcx"
  | "Png"
  | "Pnm"
  | "Psd"
  | "Qoi"
  | "Raf"
  | "Rw2"
  | "Svg"
  | "Tga"
  | "Tiff"
  | "WebP"
  | "Wmf"
  | "Xbm"
  | "Xpm";

/** How `Document.impose` puts pages on sheets; only `NUp` is implemented. */
export type Imposition = "Booklet" | "NUp" | "Poster" | "Tile";

/** A save optimization. */
export type Optimization = "CompressStreams" | "Deduplicate" | "Linearize" | "ObjectStreams" | "SubsetFonts";

/** A format `Document.convertTo` writes; `Docx`, `Json`, `Xlsx` and `Xml` fail with `NotImplemented`. */
export type OutputFormat = "Docx" | "Html" | "Json" | "Markdown" | "Text" | "Xlsx" | "Xml";

/** A permission a password may deny. */
export type Permission = "Annotate" | "Assemble" | "Copy" | "Edit" | "FillForms" | "Print" | "PrintHighQuality";

/** An image format a render writes. */
export type RasterFormat = "Heif" | "Jpeg" | "Png" | "Tiff";

/** What a render is for. */
export type RenderUsage = "Display" | "Print";

/** A certificate's revocation status. */
export type Revocation = "Good" | "Revoked" | "Unknown";

/** How a save writes. */
export type SaveMode = "InPlace" | "Incremental" | "Rewrite";

/** A signature's kind (ISO 32000-2:2020, 12.8.2.2, 12.8.5). */
export type SignatureKind =
  "Approval" | "Certification" | "CertificationAnnotations" | "CertificationForms" | "DocumentTimestamp";

/** Where split parts start. */
export type SplitBy = "Bookmarks" | "Pages" | "Ranges" | "Size";

/** A standard to conform to. */
export type Standard =
  | "FacturX"
  | "Pdf"
  | "PdfA1A"
  | "PdfA1B"
  | "PdfA2A"
  | "PdfA2B"
  | "PdfA2U"
  | "PdfA3A"
  | "PdfA3B"
  | "PdfA3U"
  | "PdfA4"
  | "PdfA4E"
  | "PdfA4F"
  | "PdfE1"
  | "PdfUa1"
  | "PdfUa2"
  | "PdfVt"
  | "PdfX1A"
  | "PdfX3"
  | "PdfX4"
  | "PdfX6";

/** Writing direction; `Auto`: from the text. */
export type TextDirection = "Auto" | "LeftToRight" | "RightToLeft" | "Vertical";

/** How a document is protected. */
export interface Encryption {
  /** Certificate-based rather than password-based. */
  readonly certificate: boolean;
  readonly cipher: Cipher;
  /** What is denied. */
  readonly restrictions: readonly Permission[];
}

/** Called with work done of the total, a total of 0 meaning not yet known; `true` goes on, anything else cancels. */
export type Progress = (done: number, total: number) => boolean;

/** Options for `Document.save`; unset is the default. */
export interface SaveOptions {
  /** Let `standards` or `version` drop what they forbid. */
  readonly allowLoss?: boolean;
  /** Allow invalidating signatures. */
  readonly breakSignatures?: boolean;
  /** Unset keeps the protection, `Unencrypted` removes it, the others protect with a password. */
  readonly cipher?: Cipher;
  /** To convert the colours pages draw to; all but `Gray` fail with `NotImplemented`. */
  readonly colorSpace?: ColorSpace;
  /** The JPEG quality of 8-bit images, 1 to 100. */
  readonly imageQuality?: number;
  /** The pixels per inch images are downsampled to, from 1. */
  readonly imageResolution?: number;
  /** Unset is `Rewrite`. */
  readonly mode?: SaveMode;
  /** `Linearize` fails with `NotImplemented`. */
  readonly optimizations?: readonly Optimization[];
  /** Opens the file without `restrictions`; unset is `userPassword`. */
  readonly ownerPassword?: string;
  /** Certificates to encrypt for, instead of passwords. */
  readonly recipients?: Uint8Array;
  /** What the user password denies. */
  readonly restrictions?: readonly Permission[];
  /** To conform to. */
  readonly standards?: readonly Standard[];
  /** Opens the file; if only `ownerPassword` is set, it opens without a password. */
  readonly userPassword?: string;
  /** The PDF version to write, `[major, minor]`. */
  readonly version?: readonly [number, number];
}

/** What a save did. */
export interface SaveReport {
  /** Fields of the signatures it invalidated. */
  readonly brokenSignatures: readonly string[];
  /** Bytes written. */
  readonly length: number;
}

/** Options for `Document.split`. */
export interface SplitOptions {
  /** Leave out what a part cannot keep instead of failing with `LossRefused`. */
  readonly allowLoss?: boolean;
  /** Where parts start; unset is `Pages`. */
  readonly by?: SplitBy;
  /** Pages per part, for `Pages`. */
  readonly count?: number;
  /** First pages of the parts, for `Ranges`. */
  readonly starts?: readonly number[];
}

/** Options for `Document.impose`; sizes in points. */
export interface ImposeOptions {
  /** Leave out what the sheets cannot keep instead of failing with `LossRefused`. */
  readonly allowLoss?: boolean;
  /** Cells across a sheet; unset 2. */
  readonly columns?: number;
  /** Unset: `NUp`. */
  readonly kind?: Imposition;
  /** Around the sheet and between cells; unset 0. */
  readonly margin?: number;
  /** Cells down a sheet; unset 1. */
  readonly rows?: number;
  /** Unset: A4 landscape. */
  readonly sheetHeight?: number;
  /** Unset: A4 landscape. */
  readonly sheetWidth?: number;
}

/** The document information dictionary (ISO 32000-2:2020, 14.3.3); an absent entry empty, dates ISO 8601. */
export interface InfoDictionary {
  readonly author: string;
  readonly created: string;
  readonly creator: string;
  readonly keywords: string;
  readonly modified: string;
  readonly producer: string;
  readonly subject: string;
  readonly title: string;
}

/** Options for `Document.insertBlankPage`; sizes in points, unset A4. */
export interface InsertBlankPageOptions {
  readonly height?: number;
  /** The new page's position; unset after the last page. */
  readonly index?: number;
  readonly width?: number;
}

/** Options for `Document.insertPages`. */
export interface InsertPagesOptions {
  /** Leave out what this document cannot keep instead of failing with `LossRefused`. */
  readonly allowLoss?: boolean;
  /** Where they go; unset after the last page. */
  readonly index?: number;
  /** In this order; unset all. */
  readonly pages?: readonly number[];
}

/** Options for `Page.drawImage`; points from the top-left of the displayed page. */
export interface DrawImageOptions {
  /** Unset detects it. */
  readonly format?: ImageFormat;
  /** Which image of a multi-image file. */
  readonly frame?: number;
  /** Unset: from `width`, or the image's height at 72 DPI. */
  readonly height?: number;
  readonly ignoreOrientation?: boolean;
  /** Unset: 1. */
  readonly opacity?: number;
  /** Unset: from `height`, or the image's width at 72 DPI. */
  readonly width?: number;
  readonly x?: number;
  readonly y?: number;
}

/** Options for `Page.drawPath`; points from the top-left of the displayed page, path data as in SVG 2, 9.3. */
export interface DrawPathOptions {
  /** Unset: `Normal`. */
  readonly blendMode?: BlendMode;
  /** Path data clipping the drawing; unset or empty none. */
  readonly clip?: string;
  /** Dash pattern lengths; unset or empty: solid. */
  readonly dash?: readonly number[];
  /** `#rgb`, `#rrggbb` or `device-cmyk()`; unset or empty none. */
  readonly fill?: string;
  /** Unset: `NonZero`. */
  readonly fillRule?: FillRule;
  /** Unset: 1. */
  readonly opacity?: number;
  readonly path?: string;
  /** Must be empty: not implemented. */
  readonly pattern?: string;
  /** Tile size of `pattern`; unset: 10. */
  readonly patternSize?: number;
  /** As `fill`. */
  readonly stroke?: string;
  /** Unset: 1. */
  readonly strokeWidth?: number;
}

/** Options for `Page.drawText`; points from the top-left of the displayed page. */
export interface DrawTextOptions {
  /** Unset: `Start`. */
  readonly align?: Align;
  /** `#rgb`, `#rrggbb` or `device-cmyk()`; unset or empty black. */
  readonly color?: string;
  /** Unset: `Auto`. `Vertical` fails with `NotImplemented`. */
  readonly direction?: TextDirection;
  /** Fonts, named as `font`, tried in order for characters `font` lacks. */
  readonly fallback?: readonly string[];
  /** A standard Latin font (ISO 32000-2:2020, 9.6.2.2) or an added one's `FontInfo.baseFont`; unset or empty Helvetica. */
  readonly font?: string;
  /** Unset: 12. */
  readonly fontSize?: number;
  /** Unset: 1.2 × `fontSize`. */
  readonly lineHeight?: number;
  /** Unset: 1. */
  readonly opacity?: number;
  readonly text?: string;
  /** Wrap within this width; unset: no wrapping. */
  readonly width?: number;
  readonly x?: number;
  /** The top of the first line. */
  readonly y?: number;
}

/** Options for `Page.editText`; the box in points from the top-left of the displayed page. */
export interface EditTextOptions {
  /** `#rgb`, `#rrggbb` or `device-cmyk()`; unset keeps it, empty black. */
  readonly color?: string;
  /** Fonts, named as `font`, tried in order for new characters their font lacks. */
  readonly fallback?: readonly string[];
  /** A font as `DrawTextOptions.font` names it; unset keeps it, empty Helvetica. */
  readonly font?: string;
  /** Unset keeps it. */
  readonly fontSize?: number;
  readonly height?: number;
  /** The new text, U+000A starting a line; unset keeps the old, empty removes it. */
  readonly text?: string;
  readonly width?: number;
  readonly x?: number;
  readonly y?: number;
}

/** Options for `Document.replaceText`. */
export interface ReplaceTextOptions {
  readonly caseSensitive?: boolean;
  /** Fonts, named as `DrawTextOptions.font`, tried in order for characters the match's font lacks. */
  readonly fallback?: readonly string[];
  /** Unset all, empty none. */
  readonly pages?: readonly number[];
  readonly query?: string;
  /** `query` is a regular expression, its groups filling `$1` or `$name` in `replacement`; `$$` is `$`. */
  readonly regex?: boolean;
  /** Unset or empty removes each match. */
  readonly replacement?: string;
  readonly wholeWords?: boolean;
}

/** Options for `Document.stamp`; sizes in points of the displayed page. */
export interface StampOptions {
  /** Unset: `Center`. */
  readonly anchor?: Anchor;
  /** The first Bates number; unset 1. */
  readonly batesStart?: number;
  /** `#rgb`, `#rrggbb` or `device-cmyk()`; unset or empty black. */
  readonly color?: string;
  /** Clockwise, about the stamp's centre. */
  readonly degrees?: number;
  /** A standard Latin font (ISO 32000-2:2020, 9.6.2.2); unset or empty Helvetica. */
  readonly font?: string;
  /** Unset: 12. */
  readonly fontSize?: number;
  /** An image's; unset: from `width`, or its height at 72 DPI. */
  readonly height?: number;
  /** From the page edges `anchor` touches; unset 0. */
  readonly margin?: number;
  /** Unset: 1. */
  readonly opacity?: number;
  /** Unset all, empty none. */
  readonly pages?: readonly number[];
  /** With the placeholders `Document.stamp` names. */
  readonly text?: string;
  /** Beneath the page's content. */
  readonly under?: boolean;
  /** An image's; unset: from `height`, or its width at 72 DPI. */
  readonly width?: number;
}

/** Options for `Page.setBoundary`, in default user space. */
export interface SetBoundaryOptions {
  readonly height?: number;
  /** Unset: `Crop`. */
  readonly kind?: Boundary;
  readonly width?: number;
  readonly x?: number;
  readonly y?: number;
}

/** Options for `Document.convertTo`; unset is the default. */
export interface ConvertToOptions {
  /** Unset: `Text`. */
  readonly format?: OutputFormat;
  /** Unset every page in order, empty none; in the order listed, a page twice written twice. */
  readonly pages?: readonly number[];
}

/** Options for `Page.render`; unset is the default. */
export interface RenderOptions {
  /** Unset: `Rgb`. */
  readonly colorSpace?: ColorSpace;
  /** The longer side in pixels, 1 to 65,536; overrides `resolution`. A JPEG side past 65,535 fails `LimitExceeded`. */
  readonly fit?: number;
  /** Unset: `Png`. */
  readonly format?: RasterFormat;
  /** Must be empty: no layer can exist yet. */
  readonly hiddenLayers?: readonly never[];
  /** JPEG quality, 1 to 100; unset: 85. */
  readonly quality?: number;
  /** Pixels per inch, 1 to 4800; unset: 72. */
  readonly resolution?: number;
  /** Unset: `Display`. */
  readonly usage?: RenderUsage;
}

/** A deviation from a standard; `null` when unknown. */
export interface Deviation {
  /** Standard and clause, e.g. `ISO 32000-2:2020, 7.5.4`. */
  readonly clause: string;
  readonly message: string;
  readonly objectNumber: number | null;
  /** The byte offset in the source. */
  readonly offset: number | null;
  /** The page index. */
  readonly page: number | null;
}

/** An annotation's properties; places in points from the top-left of the displayed page; empty for none. */
export interface AnnotationInfo {
  /** Of every kind but `Widget` and `Media`. */
  readonly author: string;
  /** A redaction mark's interior colour, else the colour. */
  readonly color: string;
  readonly contents: string;
  readonly height: number;
  /** A note's icon. */
  readonly icon: string;
  readonly kind: AnnotationKind;
  /** Of a line or polyline. */
  readonly lineEnding: LineEnding;
  /** ISO date. */
  readonly modified: string;
  /** File name of attached data. */
  readonly name: string;
  readonly opacity: number;
  /** SVG path data of a line, polygon, polyline or ink. */
  readonly path: string;
  /** Has a popup. */
  readonly popup: boolean;
  /** Eight numbers per quadrilateral. */
  readonly quads: readonly number[];
  /** A link's target, as `BookmarkInfo.target`. */
  readonly target: string;
  readonly width: number;
  readonly x: number;
  readonly y: number;
}

/** A block's text and place in points from the top-left of the displayed page. */
export interface Block {
  /** Heading level, 0 for none. */
  readonly heading: number;
  readonly height: number;
  readonly text: string;
  readonly width: number;
  readonly x: number;
  readonly y: number;
}

/** Text in one font and color, placed in points from the top-left of the displayed page. */
export interface TextSpan {
  /** `#rrggbb` or `device-cmyk()`; empty for a pattern or no colour. */
  readonly color: string;
  /** `BaseFont`, empty for a Type 3 font. */
  readonly font: string;
  /** As displayed. */
  readonly fontSize: number;
  readonly height: number;
  /** Not read yet. */
  readonly layer: null;
  readonly opacity: number;
  readonly text: string;
  readonly width: number;
  readonly x: number;
  readonly y: number;
}

/** A search hit's page, text and place in points from the top-left of the displayed page; one per line a match spans. */
export interface Hit {
  readonly height: number;
  readonly page: number;
  readonly text: string;
  readonly width: number;
  readonly x: number;
  readonly y: number;
}

/** A frame of an image file as `Page.drawImage` draws it by default, turned as its orientation says. */
export interface ImageFrame {
  /** In pixels. */
  readonly height: number;
  /** Pixels an inch across; `null` when the file gives none. */
  readonly horizontalResolution: number | null;
  /** Pixels an inch down; `null` when the file gives none. */
  readonly verticalResolution: number | null;
  /** In pixels. */
  readonly width: number;
}

/** The frames of an image file, in file order, read one at a time. */
export interface ImageFrames extends AsyncIterable<ImageFrame> {
  /** How many there are. */
  readonly count: number;
}

/** Options for `Page.addAnnotation`; points from the top-left of the displayed page. */
export interface AddAnnotationOptions {
  readonly author?: string;
  /** `#rgb`, `#rrggbb` or `device-cmyk()`, for `Redact` its interior colour; unset or empty the kind's default. */
  readonly color?: string;
  readonly contents?: string;
  readonly height?: number;
  /** A `Note`'s icon; unset or empty `Note`. */
  readonly icon?: string;
  /** Unset: `Note`. */
  readonly kind?: AnnotationKind;
  /** At a line's or polyline's last point; unset: `Plain`. */
  readonly lineEnding?: LineEnding;
  /** File name of attached data. */
  readonly name?: string;
  /** Unset: 1. */
  readonly opacity?: number;
  /** SVG path data of straight segments for `Line`, `Polygon`, `Polyline` and `Ink`. */
  readonly path?: string;
  /** Adds a `Note`'s popup. */
  readonly popup?: boolean;
  /** Eight numbers per quadrilateral; unset or empty: the rectangle. */
  readonly quads?: readonly number[];
  /** A `Link`'s target, as `BookmarkInfo.target`. */
  readonly target?: string;
  readonly width?: number;
  readonly x?: number;
  readonly y?: number;
}

/** Options for `Annotation.setInfo`, as `AddAnnotationOptions`; unset changes nothing, an empty string removes. */
export interface SetAnnotationInfoOptions {
  readonly author?: string;
  /** Empty: the kind's default. */
  readonly color?: string;
  readonly contents?: string;
  readonly height?: number;
  readonly opacity?: number;
  readonly target?: string;
  readonly width?: number;
  readonly x?: number;
  readonly y?: number;
}

/** An annotation holding `handle`; set by `Annotation`, whose constructor is private. */
let newAnnotation: (handle: number) => Annotation;

/** An annotation on a page; fails `StaleHandle` once its page no longer lists it. */
export class Annotation {
  static {
    newAnnotation = (handle) => hold(new Annotation(), handle);
  }

  private constructor() {}

  /** Removes the annotation and its popup from the page; a popup or a form field's widget fails `InvalidArgument`. */
  async delete(): Promise<void> {
    return call("deleteAnnotation", handles.get(this) ?? 0);
  }

  /** Its properties. */
  async info(): Promise<AnnotationInfo> {
    return call("annotationInfo", handles.get(this) ?? 0);
  }

  /** Sets the properties `options` gives. */
  async setInfo(options: SetAnnotationInfoOptions): Promise<void> {
    return call("setAnnotationInfo", { annotation: handles.get(this) ?? 0, options });
  }
}

/** A form field's properties; its first widget's place in points from the top-left of the displayed page. */
export interface FieldInfo {
  /** JavaScript that computes the value, never run. */
  readonly calculationScript: string;
  /** A dropdown's or list's export values; what a checkbox or radio group takes but `Off`. */
  readonly choices: readonly string[];
  /** JavaScript that formats the value, never run. */
  readonly formatScript: string;
  readonly height: number;
  readonly kind: FieldKind;
  /** Fully qualified. */
  readonly name: string;
  /** The first widget's page; `null` for no widget. */
  readonly page: number | null;
  readonly readOnly: boolean;
  readonly required: boolean;
  readonly tooltip: string;
  /** JavaScript that checks a new value, never run. */
  readonly validationScript: string;
  /** Several selected choices separated by line feeds. */
  readonly value: string;
  readonly width: number;
  readonly x: number;
  readonly y: number;
}

/** A form field holding `handle`; set by `Field`, whose constructor is private. */
let newField: (handle: number) => Field;

/** A terminal form field; fails `StaleHandle` once the form no longer holds it. */
export class Field {
  static {
    newField = (handle) => hold(new Field(), handle);
  }

  private constructor() {}

  /** Removes the field, its widgets from their pages and it from the form's calculation order. */
  async delete(): Promise<void> {
    return call("deleteField", handles.get(this) ?? 0);
  }

  /** Its kind, value, choices, flags, tooltip and scripts, and its first widget's page and place. */
  async info(): Promise<FieldInfo> {
    return call("fieldInfo", handles.get(this) ?? 0);
  }

  /** Fills the field with `value` and redraws its widgets; runs no script. */
  async setValue(options: { readonly value: string }): Promise<void> {
    return call("setValue", { field: handles.get(this) ?? 0, options });
  }
}

/** A bookmark's title, target, open state, style and colour (ISO 32000-2:2020, 12.3.3). */
export interface BookmarkInfo {
  readonly bold: boolean;
  /** Empty for none. */
  readonly color: string;
  readonly italic: boolean;
  /** Children shown. */
  readonly open: boolean;
  /** A URI other than `javascript:`, or `#` and an RFC 8118 fragment such as `#page=3`; empty for nowhere. */
  readonly target: string;
  readonly title: string;
}

/** Options for `Document.addBookmark`. */
export interface AddBookmarkOptions {
  readonly bold?: boolean;
  /** `#rgb`, `#rrggbb`; unset or empty none. */
  readonly color?: string;
  /** Position among siblings; unset last. */
  readonly index?: number;
  readonly italic?: boolean;
  /** Children shown. */
  readonly open?: boolean;
  /** As `BookmarkInfo.target`; unset or empty nowhere. */
  readonly target?: string;
  readonly title?: string;
}

/** A bookmark holding `handle`; set by `Bookmark`, whose constructor is private. */
let newBookmark: (handle: number) => Bookmark;

/** A bookmark (outline item). */
export class Bookmark {
  static {
    newBookmark = (handle) => hold(new Bookmark(), handle);
  }

  private constructor() {}

  /** The nested bookmarks, as listed now. */
  children(): AsyncIterable<Bookmark> {
    return cursor(
      this,
      async () => call("children", handles.get(this) ?? 0),
      async (handle) => call("nextBookmark", handle),
      newBookmark,
    );
  }

  /** Its title, target, open state, style and colour. */
  async info(): Promise<BookmarkInfo> {
    return call("bookmarkInfo", handles.get(this) ?? 0);
  }
}

/** A font's name, kind and embedding (ISO 32000-2:2020, 9.5). */
export interface FontInfo {
  /** The PostScript name. */
  readonly baseFont: string;
  readonly embedded: boolean;
  readonly kind: FontKind;
  /** Only the glyphs used are embedded. */
  readonly subset: boolean;
}

/** A font holding `handle`; set by `Font`, whose constructor is private. */
let newFont: (handle: number) => Font;

/** A font the document uses. */
export class Font {
  static {
    newFont = (handle) => hold(new Font(), handle);
  }

  private constructor() {}

  /** Its name, kind and embedding. */
  async info(): Promise<FontInfo> {
    return call("fontInfo", handles.get(this) ?? 0);
  }
}

/**
 * A signature's field, signer and properties (ISO 32000-2:2020, 12.8.1); an absent entry empty, dates ISO 8601.
 * Certificates are DER, concatenated.
 */
export interface SignatureInfo {
  /** The signer's certificate chain, signer first. */
  readonly certificates: Uint8Array;
  readonly contact: string;
  readonly digest: Digest;
  /** The signature field's full name. */
  readonly field: string;
  readonly kind: SignatureKind;
  readonly location: string;
  readonly reason: string;
  /** The signer certificate's subject (RFC 4514). */
  readonly signer: string;
  readonly signingTime: string;
  /** The timestamp token's date; empty for none. */
  readonly timestampTime: string;
}

/** What `Signature.verify` found. */
export interface Verification {
  readonly changes: ChangeStatus;
  /** The signed bytes are unchanged. */
  readonly intact: boolean;
  readonly revocation: Revocation;
  /** The chain reaches one of `VerifyOptions.roots`. */
  readonly trusted: boolean;
}

/** Options for `Signature.verify`; certificates, revocation lists and OCSP responses DER, concatenated. */
export interface VerifyOptions {
  /** Certificate revocation lists beyond the file's. */
  readonly crls?: Uint8Array;
  /** OCSP responses beyond the file's. */
  readonly ocsp?: Uint8Array;
  /** Trusted root certificates; unset none. */
  readonly roots?: Uint8Array;
  /** The validation date, ISO 8601; unset or empty now. */
  readonly time?: string;
}

/** Options for `Document.prepareSignature`; unset is the default, certificates DER, concatenated. */
export interface PrepareSignatureOptions {
  /** The signer's certificate chain, signer first. */
  readonly certificates?: Uint8Array;
  readonly contact?: string;
  /** Unset: `Sha256`. */
  readonly digest?: Digest;
  /** The full name of an unsigned signature field; unset or empty: a new invisible one. */
  readonly field?: string;
  /** Unset: `Approval`. */
  readonly kind?: SignatureKind;
  readonly location?: string;
  readonly reason?: string;
}

/** Options for `PendingSignature.finalize`. */
export interface FinalizeSignatureOptions {
  /** The signer's private key (PKCS #8, DER), used when `signature` is empty; fails `NotImplemented`. */
  readonly privateKey?: Uint8Array;
  /** The signer's signature over `toSign`. */
  readonly signature?: Uint8Array;
  /** An RFC 3161 token over the signature; unset or empty none. */
  readonly timestamp?: Uint8Array;
}

/** A pending signature holding `handle`; set by `PendingSignature`, whose constructor is private. */
let newPendingSignature: (handle: number) => PendingSignature;

/** A prepared signature waiting for the signer. */
export class PendingSignature {
  static {
    newPendingSignature = (handle) => hold(new PendingSignature(), handle);
  }

  private constructor() {}

  /** Writes the signature, certificates and timestamp into the prepared file; a second call fails `InvalidArgument`. */
  async finalize(options: FinalizeSignatureOptions): Promise<void> {
    return call("finalize", { options, pending: handles.get(this) ?? 0 });
  }

  /** The bytes the signer signs: the DER signed attributes (RFC 5652, 5.4). */
  async toSign(): Promise<Uint8Array> {
    return call("toSign", handles.get(this) ?? 0);
  }
}

/** A signature holding `handle`; set by `Signature`, whose constructor is private. */
let newSignature: (handle: number) => Signature;

/** A signature in the document; fails `StaleHandle` once its field is no longer signed. */
export class Signature {
  static {
    newSignature = (handle) => hold(new Signature(), handle);
  }

  private constructor() {}

  /** Its field, signer and properties. */
  async info(): Promise<SignatureInfo> {
    return call("signatureInfo", handles.get(this) ?? 0);
  }

  /** Whether the signed bytes are intact, the signer trusted, and what changed after signing; `Signing` needed. */
  async verify(options: VerifyOptions = {}): Promise<Verification> {
    // WebAssembly has no clock: the core takes no empty time here.
    const time =
      options.time === undefined || options.time === "" ? `${new Date().toISOString().slice(0, 19)}Z` : options.time;
    return call("verify", { options: { ...options, time }, signature: handles.get(this) ?? 0 });
  }
}

/** A page holding `handle`; set by `Page`, whose constructor is private. */
let newPage: (handle: number) => Page;

/** A page. */
export class Page {
  static {
    newPage = (handle) => hold(new Page(), handle);
  }

  private constructor() {}

  /** Adds an annotation with `data`, which must be `null` for the kinds implemented. */
  async addAnnotation(data: Source | null, options: AddAnnotationOptions): Promise<Annotation> {
    const arg = { data: data === null ? null : (handles.get(data) ?? 0), options, page: handles.get(this) ?? 0 };
    return newAnnotation(await call("addAnnotation", arg));
  }

  /** The annotations, links included, as the page lists them now. */
  annotations(): AsyncIterable<Annotation> {
    return cursor(
      this,
      async () => call("annotations", handles.get(this) ?? 0),
      async (handle) => call("nextAnnotation", handle),
      newAnnotation,
    );
  }

  /**
   * The blocks in `unit`, unset `Paragraph`, as the page shows them now: characters in content order, the others in
   * reading order.
   */
  blocks(options: { readonly unit?: BlockUnit } = {}): AsyncIterable<Block> {
    return cursor(
      this,
      async () => call("blocks", { page: handles.get(this) ?? 0, unit: options.unit ?? "Paragraph" }),
      async (handle) => call("nextBlock", handle),
      (block) => block,
    );
  }

  /** A boundary: inherited, defaulted, clipped to the media box and normalized. */
  async boundary(options: { readonly kind?: Boundary } = {}): Promise<Rect> {
    return call("boundary", { kind: options.kind ?? "Crop", page: handles.get(this) ?? 0 });
  }

  /** Draws `image`, with soft mask `mask`, in `layer`; no layer can exist yet. */
  async drawImage(
    image: Source,
    mask: Source | null = null,
    _layer: null = null,
    options: DrawImageOptions = {},
  ): Promise<void> {
    return call("drawImage", {
      image: handles.get(image) ?? 0,
      mask: mask === null ? null : (handles.get(mask) ?? 0),
      options,
      page: handles.get(this) ?? 0,
    });
  }

  /** Draws lines, shapes and curves in `layer`; no layer can exist yet. */
  async drawPath(_layer: null = null, options: DrawPathOptions = {}): Promise<void> {
    return call("drawPath", { options, page: handles.get(this) ?? 0 });
  }

  /** Draws text in `layer`; no layer can exist yet. Without rendering fails `CapabilityMissing`. */
  async drawText(_layer: null = null, options: DrawTextOptions = {}): Promise<void> {
    return call("drawText", { options, page: handles.get(this) ?? 0 });
  }

  /**
   * Replaces or restyles the text whose characters' centres lie in a box. An incremental save keeps the old words in the
   * file; only redaction removes them. Without rendering fails `CapabilityMissing`.
   */
  async editText(options: EditTextOptions = {}): Promise<void> {
    return call("editText", { options, page: handles.get(this) ?? 0 });
  }

  /** The page's object. */
  async id(): Promise<ObjectId> {
    return call("pageId", handles.get(this) ?? 0);
  }

  /**
   * Writes the page as displayed to `sink` as an image, calling `progress` on this thread; rethrows what a callback
   * throws. On a page's main thread, `progress` needs cross-origin isolation, else fails `Unsupported`, as `save`
   * does, before any other check.
   */
  async render(sink: Sink, progress: Progress | null = null, options: RenderOptions = {}): Promise<void> {
    const thrown: unknown[] = [];
    const [made, transfer] = progress === null ? [null, []] : await passed(progress, thrown, "Page.render");
    const page = handles.get(this) ?? 0;
    return rethrown(
      thrown,
      writing(sink, thrown, async (into) => call("render", { options, page, progress: made, sink: into }, transfer)),
    );
  }

  /** Rotates clockwise by `degrees`, a multiple of 90. */
  async rotateBy(options: { readonly degrees: number }): Promise<void> {
    return call("rotateBy", { options, page: handles.get(this) ?? 0 });
  }

  /** The rotation in degrees: 0, 90, 180 or 270. */
  async rotation(): Promise<number> {
    return call("rotation", handles.get(this) ?? 0);
  }

  /** Scales the page, its boundaries, content and annotations by `scale` about the origin of default user space. */
  async scaleBy(options: { readonly scale: number }): Promise<void> {
    return call("scaleBy", { options, page: handles.get(this) ?? 0 });
  }

  /** Sets a boundary as the page's own; another than the media box is stored clipped to it. */
  async setBoundary(options: SetBoundaryOptions): Promise<void> {
    return call("setBoundary", { options, page: handles.get(this) ?? 0 });
  }

  /** Sets the rotation clockwise to `degrees`: 0, 90, 180 or 270. */
  async setRotation(options: { readonly degrees: number }): Promise<void> {
    return call("setRotation", { options, page: handles.get(this) ?? 0 });
  }

  /**
   * The size as displayed, in points: the crop box clipped to the media box, turned by the rotation, times `UserUnit`; 0
   * by 0 with the crop box wholly outside.
   */
  async size(): Promise<Size> {
    return call("size", handles.get(this) ?? 0);
  }

  /** The text spans as the page shows them now: in content order, or with `readingOrder` in reading order. */
  text(options: { readonly readingOrder?: boolean } = {}): AsyncIterable<TextSpan> {
    return cursor(
      this,
      async () => call("text", { page: handles.get(this) ?? 0, readingOrder: options.readingOrder ?? false }),
      async (handle) => call("nextSpan", handle),
      (span) => span,
    );
  }

  /** The matrix from displayed coordinates, points from the displayed page's top-left, to default user space. */
  async userSpaceMatrix(): Promise<Matrix> {
    return call("userSpaceMatrix", handles.get(this) ?? 0);
  }
}

/** An open PDF; `await using` closes it. */
export class Document {
  private constructor() {}

  /** Closes the document, as `close`. */
  async [Symbol.asyncDispose](): Promise<void> {
    return this.close();
  }

  /** Adds a bookmark under `parent`, or at the top level. */
  async addBookmark(parent: Bookmark | null, options: AddBookmarkOptions = {}): Promise<Bookmark> {
    const arg = {
      document: handles.get(this) ?? 0,
      options,
      parent: parent === null ? null : (handles.get(parent) ?? 0),
    };
    return newBookmark(await call("addBookmark", arg));
  }

  /**
   * Embeds a TrueType or OpenType font for `Page.drawText`: the glyphs used, or with `whole` all. Without rendering
   * fails `CapabilityMissing`.
   */
  async addFont(source: Source, options: { readonly whole?: boolean } = {}): Promise<Font> {
    const arg = { document: handles.get(this) ?? 0, options, source: handles.get(source) ?? 0 };
    return newFont(await call("addFont", arg));
  }

  /**
   * Removes the content under redaction marks, then the marks, on `pages`, unset all, empty none; calls `progress` on
   * this thread and rethrows what it throws. On a page's main thread, `progress` needs cross-origin isolation.
   */
  async applyRedactions(
    progress: Progress | null = null,
    options: { readonly pages?: readonly number[] } = {},
  ): Promise<void> {
    const thrown: unknown[] = [];
    const [made, transfer] =
      progress === null ? [null, []] : await passed(progress, thrown, "Document.applyRedactions");
    return rethrown(
      thrown,
      call("applyRedactions", { document: handles.get(this) ?? 0, options, progress: made }, transfer),
    );
  }

  /** The top-level bookmarks, as listed now. */
  bookmarks(): AsyncIterable<Bookmark> {
    return cursor(
      this,
      async () => call("bookmarks", handles.get(this) ?? 0),
      async (handle) => call("nextBookmark", handle),
      newBookmark,
    );
  }

  /** A new document with no pages, with `policy`, or the default one. */
  static async create(policy?: ResourcePolicy | null, options: CreateOptions = {}): Promise<Document> {
    const { cmaps = [], ...rest } = options;
    const arg = {
      cmaps: cmaps.map((cmap) => handles.get(cmap) ?? 0),
      options: rest,
      policy: policy === undefined || policy === null ? null : (handles.get(policy) ?? 0),
    };
    return hold(new Document(), await call("create", arg));
  }

  /** Opens `source` with `policy`, or the default one. */
  static async open(source: Source, policy?: ResourcePolicy | null, options: OpenOptions = {}): Promise<Document> {
    const { cmaps = [], ...rest } = options;
    const arg = {
      cmaps: cmaps.map((cmap) => handles.get(cmap) ?? 0),
      options: rest,
      policy: policy === undefined || policy === null ? null : (handles.get(policy) ?? 0),
      source: handles.get(source) ?? 0,
    };
    return hold(new Document(), await call("open", arg));
  }

  /** The catalog's id. */
  async catalog(): Promise<ObjectId> {
    return call("catalog", handles.get(this) ?? 0);
  }

  /** Closes the document: later calls on it and its pages fail `DocumentClosed`; closing again does nothing. */
  async close(): Promise<void> {
    return call("close", handles.get(this) ?? 0);
  }

  /**
   * Writes the text of `pages` to `sink` as plain text, Markdown or HTML, calling `progress` on this thread after each
   * page; rethrows what a callback throws. On a page's main thread, `progress` needs cross-origin isolation. Without
   * rendering fails `CapabilityMissing`.
   */
  async convertTo(sink: Sink, progress: Progress | null = null, options: ConvertToOptions = {}): Promise<void> {
    const thrown: unknown[] = [];
    const [made, transfer] = progress === null ? [null, []] : await passed(progress, thrown, "Document.convertTo");
    const document = handles.get(this) ?? 0;
    return rethrown(
      thrown,
      writing(sink, thrown, async (into) =>
        call("convertTo", { document, options, progress: made, sink: into }, transfer),
      ),
    );
  }

  /** The number of deviations not kept in `warnings`. */
  async droppedWarnings(): Promise<number> {
    return call("droppedWarnings", handles.get(this) ?? 0);
  }

  /** How the document is protected. */
  async encryption(): Promise<Encryption> {
    return call("encryption", handles.get(this) ?? 0);
  }

  /** The terminal form fields, in field tree order, as the form lists them now. */
  fields(): AsyncIterable<Field> {
    return cursor(
      this,
      async () => call("fields", handles.get(this) ?? 0),
      async (handle) => call("nextField", handle),
      newField,
    );
  }

  /** Whether the document differs from its source: an edit, or made by `create` or a split. */
  async hasChanges(): Promise<boolean> {
    return call("hasChanges", handles.get(this) ?? 0);
  }

  /**
   * A new document of the pages, several to a sheet, calling `progress` on this thread after each sheet; rethrows what
   * it throws. On a page's main thread, `progress` needs cross-origin isolation. After this document's next edit, the
   * result fails `StaleHandle`.
   */
  async impose(progress: Progress | null = null, options: ImposeOptions = {}): Promise<Document> {
    const thrown: unknown[] = [];
    const [made, transfer] = progress === null ? [null, []] : await passed(progress, thrown, "Document.impose");
    const arg = { document: handles.get(this) ?? 0, options, progress: made };
    return hold(new Document(), await rethrown(thrown, call("impose", arg, transfer)));
  }

  /** The document information dictionary. */
  async infoDictionary(): Promise<InfoDictionary> {
    return call("infoDictionary", handles.get(this) ?? 0);
  }

  /** Inserts a blank page. */
  async insertBlankPage(options: InsertBlankPageOptions = {}): Promise<Page> {
    return newPage(await call("insertBlankPage", { document: handles.get(this) ?? 0, options }));
  }

  /** Inserts pages of `source`, which may be this document. */
  async insertPages(source: Document, options: InsertPagesOptions = {}): Promise<void> {
    return call("insertPages", { document: handles.get(this) ?? 0, options, source: handles.get(source) ?? 0 });
  }

  /** An object as PDF syntax; the string `"null"` for a free or missing one. */
  async object(options: { readonly id: ObjectId }): Promise<string> {
    return call("object", { document: handles.get(this) ?? 0, id: options.id });
  }

  /** The page at `index`. */
  async page(options: { readonly index: number }): Promise<Page> {
    return newPage(await call("page", { document: handles.get(this) ?? 0, index: options.index }));
  }

  /** The number of pages. */
  async pageCount(): Promise<number> {
    return call("pageCount", handles.get(this) ?? 0);
  }

  /**
   * Saves incrementally to `sink` with room for a signature, for the caller to sign; calls `progress` on this thread
   * and rethrows what it throws. On a page's main thread, `progress` needs cross-origin isolation. Needs a file sink,
   * which JavaScript lacks, so fails `NotSeekable`; `Signing` needed.
   */
  async prepareSignature(
    sink: Sink,
    progress: Progress | null = null,
    options: PrepareSignatureOptions = {},
  ): Promise<PendingSignature> {
    const thrown: unknown[] = [];
    const [made, transfer] =
      progress === null ? [null, []] : await passed(progress, thrown, "Document.prepareSignature");
    const document = handles.get(this) ?? 0;
    const pending = await rethrown(
      thrown,
      writing(sink, thrown, async (into) =>
        call("prepareSignature", { document, options, progress: made, sink: into }, transfer),
      ),
    );
    return newPendingSignature(pending);
  }

  /**
   * Replaces each match of `query`, one over several lines as one, as `Page.editText` does; how many. All or nothing.
   * Calls `progress` on this thread for each page and rethrows what it throws. On a page's main thread, `progress`
   * needs cross-origin isolation. Without rendering fails `CapabilityMissing`.
   */
  async replaceText(progress: Progress | null = null, options: ReplaceTextOptions = {}): Promise<number> {
    const thrown: unknown[] = [];
    const [made, transfer] = progress === null ? [null, []] : await passed(progress, thrown, "Document.replaceText");
    return rethrown(
      thrown,
      call("replaceText", { document: handles.get(this) ?? 0, options, progress: made }, transfer),
    );
  }

  /**
   * Writes the document to `sink`, calling `progress` on this thread; rethrows what a callback throws. On a page's
   * main thread, `progress` needs cross-origin isolation. A `Rewrite` of the same document with the same options and
   * library version gives the same bytes on every platform, native or WebAssembly, unless the output is AES-encrypted
   * (its initialization vectors are random); RC4 output is reproducible.
   */
  async save(sink: Sink, progress: Progress | null = null, options: SaveOptions = {}): Promise<SaveReport> {
    const thrown: unknown[] = [];
    const [made, transfer] = progress === null ? [null, []] : await passed(progress, thrown, "Document.save");
    const document = handles.get(this) ?? 0;
    return rethrown(
      thrown,
      writing(sink, thrown, async (into) => call("save", { document, options, progress: made, sink: into }, transfer)),
    );
  }

  /**
   * The hits of `query` on `pages`, unset all, empty none, by page, then in reading order; without rendering,
   * searching a page fails `CapabilityMissing`.
   */
  search(options: {
    readonly caseSensitive?: boolean;
    readonly pages?: readonly number[];
    readonly query: string;
    readonly regex?: boolean;
    readonly wholeWords?: boolean;
  }): AsyncIterable<Hit> {
    return cursor(
      this,
      async () => call("search", { document: handles.get(this) ?? 0, options }),
      async (handle) => call("nextHit", handle),
      (hit) => hit,
    );
  }

  /** Sets the given entries; an empty one removes its entry. */
  async setInfoDictionary(options: { readonly [K in keyof InfoDictionary]?: string }): Promise<void> {
    return call("setInfoDictionary", { document: handles.get(this) ?? 0, options });
  }

  /** The signatures of the signed signature fields, in field tree order, as listed now. */
  signatures(): AsyncIterable<Signature> {
    return cursor(
      this,
      async () => call("signatures", handles.get(this) ?? 0),
      async (handle) => call("nextSignature", handle),
      newSignature,
    );
  }

  /** The parts, in order, one at a time; after this document's next edit, they and the iteration fail `StaleHandle`. */
  split(options: SplitOptions): AsyncIterable<Document> {
    return cursor(
      this,
      async () => call("split", { document: handles.get(this) ?? 0, options }),
      async (handle) => call("nextPart", handle),
      (part) => hold(new Document(), part),
    );
  }

  /**
   * Stamps text or `image`, one of both, on pages as an artifact, all or nothing. In the text, `{page}` becomes the
   * page's number, `{pages}` the page count and `{bates}` a number counting up from `batesStart` per stamped page. Calls
   * `progress` on this thread for each page and rethrows what it throws. On a page's main thread, `progress` needs
   * cross-origin isolation. Text without rendering fails `CapabilityMissing`.
   */
  async stamp(
    image: Source | null = null,
    progress: Progress | null = null,
    options: StampOptions = {},
  ): Promise<void> {
    const thrown: unknown[] = [];
    const [made, transfer] = progress === null ? [null, []] : await passed(progress, thrown, "Document.stamp");
    const arg = {
      document: handles.get(this) ?? 0,
      image: image === null ? null : (handles.get(image) ?? 0),
      options,
      progress: made,
    };
    return rethrown(thrown, call("stamp", arg, transfer));
  }

  /** Writes a stream's stored data to `sink`, or with `decode` its decoded data; rethrows what `sink` throws. */
  async streamData(sink: Sink, options: { readonly decode?: boolean; readonly id: ObjectId }): Promise<void> {
    const [decode, document, id] = [options.decode ?? false, handles.get(this) ?? 0, options.id];
    const thrown: unknown[] = [];
    return rethrown(
      thrown,
      writing(sink, thrown, async (into) => call("streamData", { decode, document, id, sink: into })),
    );
  }

  /** The effective version, `[major, minor]`: the header's, or the catalog's `Version` when later. */
  async version(): Promise<[number, number]> {
    return call("version", handles.get(this) ?? 0);
  }

  /** The deviations tolerated so far, up to the policy's limit. */
  warnings(): AsyncIterable<Deviation> {
    return cursor(
      this,
      async () => call("warnings", handles.get(this) ?? 0),
      async (handle) => call("nextWarning", handle),
      (deviation) => deviation,
    );
  }
}

/** The parts this module includes; `starlightpdf/without-rendering` has no `Conversion`, `Rendering` or `Signing`. */
export async function capabilities(): Promise<Capability[]> {
  return call("capabilities", undefined);
}

/** The PDF version in the header of `bytes`, as `[major, minor]`; copies only the header's 9 bytes. */
export async function headerVersion(bytes: Uint8Array): Promise<[number, number]> {
  // `%PDF-x.y` and an end-of-line marker (ISO 32000-2:2020, 7.5.2); `slice`, so a page posts no more.
  return call("headerVersion", bytes.slice(0, 9));
}

/** The frames of the image file `image`, a JPEG, PNG or TIFF, read without decoding samples. */
export async function imageFrames(image: Source): Promise<ImageFrames> {
  const start = async () => call("imageFrames", handles.get(image) ?? 0);
  const { count, cursor: begun } = await start();
  // The first iteration takes the cursor the count came from.
  let first: number | null = begun;
  const frames = cursor(
    image,
    async () => {
      const taken = first;
      first = null;
      return taken ?? (await start()).cursor;
    },
    async (handle) => call("nextImageFrame", handle),
    (frame) => frame,
  );
  return { ...frames, count };
}

/** The library's version. */
export async function libraryVersion(): Promise<string> {
  return call("libraryVersion", undefined);
}
