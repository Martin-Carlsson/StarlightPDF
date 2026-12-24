// A ZIP file of stored entries (APPNOTE 6.3.10, 4.3).
import type { Job } from "./job.svelte.ts";

const LOCAL = 0x04_03_4b_50;
const CENTRAL = 0x02_01_4b_50;
const END = 0x06_05_4b_50;
const VERSION = 20;
/** Bit 11: names are UTF-8. */
const FLAGS = 0x08_00;
/** 1980-01-01, the first date there is, so the same files give the same ZIP. */
const DATE = 0x00_21;
/** Without the Zip64 extensions, whose marks these are. */
const MAX_SIZE = 0xff_ff_ff_ff;
const MAX_ENTRIES = 0xff_ff;
/** The bytes of an entry's two headers, without its name. */
const HEADERS = 76;
/** CRC-32 and size, which end a gzip member (RFC 1952, 2.3.1). */
const GZIP_TRAILER = 8;

export interface Entry {
  readonly blob: Blob;
  readonly name: string;
}

/** `fields`, each a value and its size in bytes, little-endian. */
function pack(fields: readonly (readonly [value: number, size: 2 | 4])[]): Uint8Array<ArrayBuffer> {
  const bytes = new Uint8Array(fields.reduce((sum, [, size]) => sum + size, 0));
  const view = new DataView(bytes.buffer);
  let at = 0;
  for (const [value, size] of fields) {
    if (size === 2) {
      view.setUint16(at, value, true);
    } else {
      view.setUint32(at, value, true);
    }
    at += size;
  }
  return bytes;
}

/** The CRC-32 of `blob`, which the browser's gzip computes. */
async function crc32(blob: Blob): Promise<number> {
  const reader = blob.stream().pipeThrough(new CompressionStream("gzip")).getReader();
  let tail = new Uint8Array();
  for (let read = await reader.read(); !read.done; read = await reader.read()) {
    const end = read.value.slice(-GZIP_TRAILER);
    const joined = new Uint8Array(tail.length + end.length);
    joined.set(tail);
    joined.set(end, tail.length);
    tail = joined.slice(-GZIP_TRAILER);
  }
  return new DataView(tail.buffer).getUint32(0, true);
}

/** A ZIP of `entries`, whose names must differ; reports to `job`. */
export async function zip(entries: readonly Entry[], job: Job): Promise<Blob> {
  const paths = entries.map(({ name }) => new TextEncoder().encode(name));
  const size =
    entries.reduce((sum, { blob }) => sum + blob.size, 0) +
    paths.reduce((sum, path) => sum + HEADERS + 2 * path.length, 0);
  if (size >= MAX_SIZE || entries.length >= MAX_ENTRIES) {
    throw new RangeError("The files are too large for one ZIP");
  }
  const files: BlobPart[] = [];
  const directory: BlobPart[] = [];
  let offset = 0;
  let directorySize = 0;
  for (const [index, { blob }] of entries.entries()) {
    job.step(index, entries.length);
    const path = paths[index] ?? new Uint8Array();
    const shared = [
      [VERSION, 2],
      [FLAGS, 2],
      [0, 2],
      [0, 2],
      [DATE, 2],
      [await crc32(blob), 4],
      [blob.size, 4],
      [blob.size, 4],
      [path.length, 2],
      [0, 2],
    ] as const;
    const local = pack([[LOCAL, 4], ...shared]);
    const central = pack([[CENTRAL, 4], [VERSION, 2], ...shared, [0, 2], [0, 2], [0, 2], [0, 4], [offset, 4]]);
    files.push(local, path, blob);
    directory.push(central, path);
    offset += local.length + path.length + blob.size;
    directorySize += central.length + path.length;
  }
  job.step(entries.length, entries.length);
  const end = pack([
    [END, 4],
    [0, 2],
    [0, 2],
    [entries.length, 2],
    [entries.length, 2],
    [directorySize, 4],
    [offset, 4],
    [0, 2],
  ]);
  return new Blob([...files, ...directory, end], { type: "application/zip" });
}
