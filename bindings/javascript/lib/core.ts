// The core in this thread, its objects held by handle.
import type {
  AddAnnotationOptions,
  AddBookmarkOptions,
  AnnotationInfo,
  Block,
  BlockUnit,
  BookmarkInfo,
  Boundary,
  Capability,
  ConvertToOptions,
  CreateOptions,
  Deviation,
  DrawImageOptions,
  DrawPathOptions,
  DrawTextOptions,
  EditTextOptions,
  Encryption,
  FieldInfo,
  FinalizeSignatureOptions,
  FontInfo,
  Hit,
  ImageFrame,
  ImposeOptions,
  InfoDictionary,
  InsertBlankPageOptions,
  InsertPagesOptions,
  Matrix,
  ObjectId,
  OpenOptions,
  PrepareSignatureOptions,
  Rect,
  RenderOptions,
  ReplaceTextOptions,
  ResourcePolicyOptions,
  SaveOptions,
  SaveReport,
  SetAnnotationInfoOptions,
  SetBoundaryOptions,
  SignatureInfo,
  Size,
  SplitOptions,
  StampOptions,
  TextSpan,
  Verification,
  VerifyOptions,
} from "./index.js";
import init, {
  Annotation,
  Annotations,
  Blocks,
  Bookmark,
  Bookmarks,
  Deviations,
  Document,
  Documents,
  Field,
  Fields,
  Font,
  Hits,
  ImageFrames,
  Page,
  PendingSignature,
  ResourcePolicy,
  Signature,
  Signatures as SignatureList,
  Sink,
  Source,
  TextSpans,
  capabilities,
  headerVersion,
  imageFrames,
  libraryVersion,
  unsupported,
} from "./wasm/starlightpdf_javascript.js";
import { add, appends, type Callback, inputs, updates } from "./table.js";

/** Each operation's argument and result. */
export interface Signatures {
  addAnnotation: [{ data: number | null; options: AddAnnotationOptions; page: number }, number];
  addBookmark: [{ document: number; options: AddBookmarkOptions; parent: number | null }, number];
  addFont: [{ document: number; options: { readonly whole?: boolean }; source: number }, number];
  annotationInfo: [number, AnnotationInfo];
  annotations: [number, number];
  appendSink: [Callback<[Uint8Array]>, number];
  applyRedactions: [
    { document: number; options: { readonly pages?: readonly number[] }; progress: Callback<[number, number]> | null },
    undefined,
  ];
  blocks: [{ page: number; unit: BlockUnit }, number];
  bookmarkInfo: [number, BookmarkInfo];
  bookmarks: [number, number];
  boundary: [{ kind: Boundary; page: number }, Rect];
  capabilities: [undefined, Capability[]];
  catalog: [number, ObjectId];
  children: [number, number];
  close: [number, undefined];
  convertTo: [
    { document: number; options: ConvertToOptions; progress: Callback<[number, number]> | null; sink: number },
    undefined,
  ];
  create: [{ cmaps: number[]; options: Omit<CreateOptions, "cmaps">; policy: number | null }, number];
  deleteAnnotation: [number, undefined];
  deleteField: [number, undefined];
  drawImage: [{ image: number; mask: number | null; options: DrawImageOptions; page: number }, undefined];
  drawPath: [{ options: DrawPathOptions; page: number }, undefined];
  drawText: [{ options: DrawTextOptions; page: number }, undefined];
  droppedWarnings: [number, number];
  editText: [{ options: EditTextOptions; page: number }, undefined];
  encryption: [number, Encryption];
  fieldInfo: [number, FieldInfo];
  fields: [number, number];
  finalize: [{ options: FinalizeSignatureOptions; pending: number }, undefined];
  fontInfo: [number, FontInfo];
  free: [number, undefined];
  hasChanges: [number, boolean];
  headerVersion: [Uint8Array, [number, number]];
  imageFrames: [number, { count: number; cursor: number }];
  impose: [{ document: number; options: ImposeOptions; progress: Callback<[number, number]> | null }, number];
  infoDictionary: [number, InfoDictionary];
  insertBlankPage: [{ document: number; options: InsertBlankPageOptions }, number];
  insertPages: [{ document: number; options: InsertPagesOptions; source: number }, undefined];
  libraryVersion: [undefined, string];
  nextAnnotation: [number, number | null];
  nextBlock: [number, Block | null];
  nextBookmark: [number, number | null];
  nextField: [number, number | null];
  nextHit: [number, Hit | null];
  nextImageFrame: [number, ImageFrame | null];
  nextPart: [number, number | null];
  nextSignature: [number, number | null];
  nextSpan: [number, TextSpan | null];
  nextWarning: [number, Deviation | null];
  object: [{ document: number; id: ObjectId }, string];
  open: [{ cmaps: number[]; options: Omit<OpenOptions, "cmaps">; policy: number | null; source: number }, number];
  page: [{ document: number; index: number }, number];
  pageCount: [number, number];
  pageId: [number, ObjectId];
  policy: [ResourcePolicyOptions, number];
  prepareSignature: [
    {
      document: number;
      options: PrepareSignatureOptions;
      progress: Callback<[number, number]> | null;
      sink: number;
    },
    number,
  ];
  render: [
    { options: RenderOptions; page: number; progress: Callback<[number, number]> | null; sink: number },
    undefined,
  ];
  replaceText: [{ document: number; options: ReplaceTextOptions; progress: Callback<[number, number]> | null }, number];
  rotateBy: [{ options: { readonly degrees: number }; page: number }, undefined];
  rotation: [number, number];
  save: [
    { document: number; options: SaveOptions; progress: Callback<[number, number]> | null; sink: number },
    SaveReport,
  ];
  scaleBy: [{ options: { readonly scale: number }; page: number }, undefined];
  search: [
    {
      document: number;
      options: {
        readonly caseSensitive?: boolean;
        readonly pages?: readonly number[];
        readonly query: string;
        readonly regex?: boolean;
        readonly wholeWords?: boolean;
      };
    },
    number,
  ];
  setAnnotationInfo: [{ annotation: number; options: SetAnnotationInfoOptions }, undefined];
  setBoundary: [{ options: SetBoundaryOptions; page: number }, undefined];
  setInfoDictionary: [{ document: number; options: { readonly [K in keyof InfoDictionary]?: string } }, undefined];
  setRotation: [{ options: { readonly degrees: number }; page: number }, undefined];
  setValue: [{ field: number; options: { readonly value: string } }, undefined];
  signatureInfo: [number, SignatureInfo];
  signatures: [number, number];
  sink: [undefined, number];
  size: [number, Size];
  source: [Blob | Uint8Array, number];
  split: [{ document: number; options: SplitOptions }, number];
  stamp: [
    { document: number; image: number | null; options: StampOptions; progress: Callback<[number, number]> | null },
    undefined,
  ];
  streamData: [{ decode: boolean; document: number; id: ObjectId; sink: number }, undefined];
  takeBytes: [number, Uint8Array];
  text: [{ page: number; readingOrder: boolean }, number];
  toSign: [number, Uint8Array];
  unsupported: [{ message: string; operation: string }, never];
  userSpaceMatrix: [number, Matrix];
  verify: [{ options: VerifyOptions; signature: number }, Verification];
  version: [number, [number, number]];
  warnings: [number, number];
}

/** An operation's name. */
export type Name = keyof Signatures;

const url = new URL("wasm/starlightpdf_javascript_bg.wasm", import.meta.url);
// Node.js fetches no file: URLs.
await init({
  module_or_path: url.protocol === "file:" ? (await import("node:fs/promises")).readFile(url) : url,
});

const sources = new Map<number, Source>();
const documents = new Map<number, Document>();
const pages = new Map<number, Page>();
const policies = new Map<number, ResourcePolicy>();
const sinks = new Map<number, Sink>();
const cursors = new Map<number, Deviations>();
const parts = new Map<number, Documents>();
const annotations = new Map<number, Annotation>();
const listings = new Map<number, Annotations>();
const bookmarks = new Map<number, Bookmark>();
const levels = new Map<number, Bookmarks>();
const blocks = new Map<number, Blocks>();
const fields = new Map<number, Field>();
const forms = new Map<number, Fields>();
const fonts = new Map<number, Font>();
const hits = new Map<number, Hits>();
const frames = new Map<number, ImageFrames>();
const signatures = new Map<number, Signature>();
const signatureLists = new Map<number, SignatureList>();
const pendings = new Map<number, PendingSignature>();
const spans = new Map<number, TextSpans>();
const held: Map<number, { free(): void }>[] = [
  sources,
  documents,
  pages,
  policies,
  sinks,
  cursors,
  parts,
  annotations,
  listings,
  bookmarks,
  levels,
  blocks,
  fields,
  forms,
  fonts,
  hits,
  frames,
  signatures,
  signatureLists,
  pendings,
  spans,
];
let last = 0;

/** Holds `made` in `kind`; its handle. */
function hold<T>(kind: Map<number, T>, made: T): number {
  last += 1;
  kind.set(last, made);
  return last;
}

/** The object `handle` holds in `kind`. */
function get<T>(kind: Map<number, T>, handle: number): T {
  const found = kind.get(handle);
  if (found === undefined) {
    throw new TypeError(`no object ${handle}`);
  }
  return found;
}

const operations: { [K in Name]: (arg: Signatures[K][0]) => Signatures[K][1] } = {
  addAnnotation({ data, options, page }) {
    const shared = data === null ? undefined : get(sources, data).share();
    return hold(annotations, get(pages, page).addAnnotation(shared, options));
  },
  addBookmark({ document, options, parent }) {
    const shared = parent === null ? undefined : get(bookmarks, parent).share();
    return hold(bookmarks, get(documents, document).addBookmark(shared, options));
  },
  addFont({ document, options, source }) {
    return hold(fonts, get(documents, document).addFont(get(sources, source), options));
  },
  annotationInfo(annotation) {
    return get(annotations, annotation).info();
  },
  annotations(page) {
    return hold(listings, get(pages, page).annotations());
  },
  appendSink(callback) {
    return hold(sinks, Sink.fromAppend(add(appends, callback)));
  },
  applyRedactions({ document, options, progress }) {
    const redacted = get(documents, document);
    // Added last, as the core forgets it whatever then fails.
    redacted.applyRedactions(progress === null ? undefined : add(updates, progress), options);
  },
  blocks({ page, unit }) {
    return hold(blocks, get(pages, page).blocks(unit));
  },
  bookmarkInfo(bookmark) {
    return get(bookmarks, bookmark).info();
  },
  bookmarks(document) {
    return hold(levels, get(documents, document).bookmarks());
  },
  boundary({ kind, page }) {
    return get(pages, page).boundary(kind);
  },
  capabilities() {
    return capabilities();
  },
  catalog(document) {
    return get(documents, document).catalog();
  },
  children(bookmark) {
    return hold(levels, get(bookmarks, bookmark).children());
  },
  close(document) {
    get(documents, document).close();
  },
  convertTo({ document, options, progress, sink }) {
    const [converted, into] = [get(documents, document), get(sinks, sink)];
    // Added last, as the core forgets it whatever then fails.
    converted.convertTo(into, progress === null ? undefined : add(updates, progress), options);
  },
  create({ cmaps, options, policy }) {
    const taken = cmaps.map((cmap) => get(sources, cmap).share());
    const shared = policy === null ? undefined : get(policies, policy).share();
    return hold(documents, Document.create(shared, { ...options, cmaps: taken }));
  },
  deleteAnnotation(annotation) {
    get(annotations, annotation).delete();
  },
  deleteField(field) {
    get(fields, field).delete();
  },
  drawImage({ image, mask, options, page }) {
    const shared = mask === null ? undefined : get(sources, mask).share();
    get(pages, page).drawImage(get(sources, image), shared, options);
  },
  drawPath({ options, page }) {
    get(pages, page).drawPath(options);
  },
  drawText({ options, page }) {
    get(pages, page).drawText(options);
  },
  droppedWarnings(document) {
    return Number(get(documents, document).droppedWarnings());
  },
  editText({ options, page }) {
    get(pages, page).editText(options);
  },
  encryption(document) {
    return get(documents, document).encryption();
  },
  fieldInfo(field) {
    return get(fields, field).info();
  },
  fields(document) {
    return hold(forms, get(documents, document).fields());
  },
  finalize({ options, pending }) {
    get(pendings, pending).finalize(options);
  },
  fontInfo(font) {
    return get(fonts, font).info();
  },
  free(handle) {
    for (const kind of held) {
      kind.get(handle)?.free();
      kind.delete(handle);
    }
  },
  hasChanges(document) {
    return get(documents, document).hasChanges();
  },
  headerVersion(bytes) {
    const [major = 0, minor = 0] = headerVersion(bytes);
    return [major, minor];
  },
  imageFrames(image) {
    const found = imageFrames(get(sources, image));
    return { count: found.count(), cursor: hold(frames, found) };
  },
  impose({ document, options, progress }) {
    const imposed = get(documents, document);
    // Added last, as the core forgets it whatever then fails.
    return hold(documents, imposed.impose(progress === null ? undefined : add(updates, progress), options));
  },
  infoDictionary(document) {
    return get(documents, document).infoDictionary();
  },
  insertBlankPage({ document, options }) {
    return hold(pages, get(documents, document).insertBlankPage(options));
  },
  insertPages({ document, options, source }) {
    get(documents, document).insertPages(get(documents, source), options);
  },
  libraryVersion() {
    return libraryVersion();
  },
  nextAnnotation(cursor) {
    const annotation = get(listings, cursor).next();
    return annotation === undefined ? null : hold(annotations, annotation);
  },
  nextBlock(cursor) {
    return get(blocks, cursor).next() ?? null;
  },
  nextBookmark(cursor) {
    const bookmark = get(levels, cursor).next();
    return bookmark === undefined ? null : hold(bookmarks, bookmark);
  },
  nextField(cursor) {
    const field = get(forms, cursor).next();
    return field === undefined ? null : hold(fields, field);
  },
  nextHit(cursor) {
    return get(hits, cursor).next() ?? null;
  },
  nextImageFrame(cursor) {
    return get(frames, cursor).next() ?? null;
  },
  nextPart(cursor) {
    const part = get(parts, cursor).next();
    return part === undefined ? null : hold(documents, part);
  },
  nextSignature(cursor) {
    const signature = get(signatureLists, cursor).next();
    return signature === undefined ? null : hold(signatures, signature);
  },
  nextSpan(cursor) {
    return get(spans, cursor).next() ?? null;
  },
  nextWarning(cursor) {
    const deviation = get(cursors, cursor).next();
    return deviation === undefined
      ? null
      : { ...deviation, offset: deviation.offset === null ? null : Number(deviation.offset) };
  },
  object({ document, id }) {
    return get(documents, document).object(id);
  },
  open({ cmaps, options, policy, source }) {
    const [opened, taken] = [get(sources, source), cmaps.map((cmap) => get(sources, cmap).share())];
    const shared = policy === null ? undefined : get(policies, policy).share();
    return hold(
      documents,
      Document.open(
        opened,
        shared,
        [...(options.cmapNames ?? [])],
        taken,
        options.password ?? "",
        options.strict ?? false,
      ),
    );
  },
  page({ document, index }) {
    return hold(pages, get(documents, document).page(index));
  },
  pageCount(document) {
    return get(documents, document).pageCount();
  },
  pageId(page) {
    return get(pages, page).id();
  },
  policy(options) {
    return hold(policies, ResourcePolicy.create(options));
  },
  prepareSignature({ document, options, progress, sink }) {
    const [prepared, into] = [get(documents, document), get(sinks, sink)];
    // Added last, as the core forgets it whatever then fails.
    return hold(
      pendings,
      prepared.prepareSignature(into, progress === null ? undefined : add(updates, progress), options),
    );
  },
  render({ options, page, progress, sink }) {
    const [shown, into] = [get(pages, page), get(sinks, sink)];
    // Added last, as the core forgets it whatever then fails.
    shown.render(into, progress === null ? undefined : add(updates, progress), options);
  },
  replaceText({ document, options, progress }) {
    const replaced = get(documents, document);
    // Added last, as the core forgets it whatever then fails.
    return Number(replaced.replaceText(progress === null ? undefined : add(updates, progress), options));
  },
  rotateBy({ options, page }) {
    get(pages, page).rotateBy(options);
  },
  rotation(page) {
    return get(pages, page).rotation();
  },
  save({ document, options, progress, sink }) {
    const [saved, into] = [get(documents, document), get(sinks, sink)];
    // Added last, as the core forgets it whatever then fails.
    const report = saved.save(into, progress === null ? undefined : add(updates, progress), options);
    return { brokenSignatures: report.brokenSignatures, length: Number(report.length) };
  },
  scaleBy({ options, page }) {
    get(pages, page).scaleBy(options);
  },
  search({ document, options }) {
    return hold(hits, get(documents, document).search(options));
  },
  setAnnotationInfo({ annotation, options }) {
    get(annotations, annotation).setInfo(options);
  },
  setBoundary({ options, page }) {
    get(pages, page).setBoundary(options);
  },
  setInfoDictionary({ document, options }) {
    get(documents, document).setInfoDictionary(options);
  },
  setRotation({ options, page }) {
    get(pages, page).setRotation(options);
  },
  setValue({ field, options }) {
    get(fields, field).setValue(options);
  },
  signatureInfo(signature) {
    return get(signatures, signature).info();
  },
  signatures(document) {
    return hold(signatureLists, get(documents, document).signatures());
  },
  sink() {
    return hold(sinks, Sink.inMemory());
  },
  size(page) {
    return get(pages, page).size();
  },
  source(input) {
    const size = BigInt(input instanceof Blob ? input.size : input.length);
    return hold(sources, Source.fromTable(add(inputs, input), size));
  },
  split({ document, options }) {
    return hold(parts, get(documents, document).split(options));
  },
  stamp({ document, image, options, progress }) {
    const [stamped, shared] = [get(documents, document), image === null ? undefined : get(sources, image).share()];
    // Added last, as the core forgets it whatever then fails.
    stamped.stamp(shared, progress === null ? undefined : add(updates, progress), options);
  },
  streamData({ decode, document, id, sink }) {
    get(documents, document).streamData(get(sinks, sink), id, decode);
  },
  takeBytes(sink) {
    return get(sinks, sink).takeBytes();
  },
  text({ page, readingOrder }) {
    return hold(spans, get(pages, page).text(readingOrder));
  },
  toSign(pending) {
    return get(pendings, pending).toSign();
  },
  unsupported({ message, operation }) {
    throw unsupported(operation, message);
  },
  userSpaceMatrix(page) {
    return get(pages, page).userSpaceMatrix();
  },
  verify({ options, signature }) {
    return get(signatures, signature).verify(options);
  },
  version(document) {
    const [major = 0, minor = 0] = get(documents, document).version();
    return [major, minor];
  },
  warnings(document) {
    return hold(cursors, get(documents, document).warnings());
  },
};

/** Runs operation `name` on `arg`. */
export function perform<K extends Name>(name: K, arg: Signatures[K][0]): Signatures[K][1] {
  // A worker message names it, so an inherited name such as `constructor` must not be called.
  if (!Object.hasOwn(operations, name)) {
    throw new TypeError(`no operation ${name}`);
  }
  return operations[name](arg);
}
