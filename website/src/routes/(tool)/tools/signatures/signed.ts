// The part of a file that a signature covers.
import type { Digest, SignatureInfo, Document as Whole } from "starlightpdf";
import type { PdfSource } from "../../desk/source.ts";
import { loadLibrary } from "../../library.ts";

/** Where the signed bytes start, how many there are, and the same of those after the signature (ISO 32000-2:2020, 12.8.1). */
const RANGE = /\/ByteRange\s*\[\s*(\d+)\s+(\d+)\s+(\d+)\s+(\d+)\s*\]/gu;
/** In bytes: read at a time, and how much two such parts share, which is more than a range takes. */
const [PIECE, SHARED] = [0x1_00_00_00, 1024];
/** More are not looked at: a file can hold any number that are none. */
const MOST = 100;
const HEX = 16;
const HASHES: Readonly<Record<Digest, string>> = {
  Sha1: "SHA-1",
  Sha256: "SHA-256",
  Sha384: "SHA-384",
  Sha512: "SHA-512",
};

interface Range {
  readonly next: number;
  readonly rest: number;
  readonly size: number;
  readonly start: number;
}

/** The signature in the file as it was when signed. */
export interface Signed {
  readonly info: SignatureInfo;
  readonly intact: boolean;
  readonly range: Range;
}

/** Those in `blob`, by where they end. */
async function rangesIn(blob: Blob): Promise<Map<number, Range>> {
  const found = new Map<number, Range>();
  const latin = new TextDecoder("latin1");
  for (let at = 0; at < blob.size && found.size < MOST; at += PIECE) {
    const text = latin.decode(await blob.slice(at, at + PIECE + SHARED).arrayBuffer());
    for (const [, ...numbers] of text.matchAll(RANGE)) {
      const [start = 0, size = 0, next = 0, rest = 0] = numbers.map(Number);
      if (found.size < MOST && next + rest <= blob.size) {
        found.set(next + rest, { next, rest, size, start });
      }
    }
  }
  return found;
}

/** The one in `pdf` that signs all of it and is `info`'s; null for none. */
async function wholeIn(pdf: Whole, info: SignatureInfo): Promise<Omit<Signed, "range"> | null> {
  for await (const signature of pdf.signatures()) {
    const then = await signature.info().catch(() => null);
    const verified = await signature.verify().catch(() => null);
    const same = then?.field === info.field && String(then.certificates) === String(info.certificates);
    if (same && verified?.changes === "Unchanged") {
      return { info: then, intact: verified.intact };
    }
  }
  return null;
}

/** What `info`, of a signature in `source`, was when signed; null if that cannot be told. */
export async function asSigned({ blob, password }: PdfSource, info: SignatureInfo): Promise<Signed | null> {
  const { Document, Source } = await loadLibrary();
  for (const [end, range] of await rangesIn(blob)) {
    try {
      const source = await Source.fromBlob(blob.slice(0, end));
      const pdf = await Document.open(source, null, { strict: false, ...(password !== undefined && { password }) });
      try {
        const found = await wholeIn(pdf, info);
        if (found) {
          return { ...found, range };
        }
      } finally {
        await pdf.close();
      }
    } catch {
      // It was not a file that ended there.
    }
  }
  return null;
}

/** Whether `signed` holds the digest of what it covers in `blob`: then only the signature is damaged. */
export async function holdsDigest(blob: Blob, { info, range }: Signed): Promise<boolean> {
  const { next, rest, size, start } = range;
  const covered = await new Blob([blob.slice(start, start + size), blob.slice(next, next + rest)]).arrayBuffer();
  const digest = new Uint8Array(await crypto.subtle.digest(HASHES[info.digest], covered));
  const text = [...digest].map((byte) => byte.toString(HEX).padStart(2, "0")).join("");
  return (await blob.slice(start + size, next).text()).toLowerCase().includes(text);
}
