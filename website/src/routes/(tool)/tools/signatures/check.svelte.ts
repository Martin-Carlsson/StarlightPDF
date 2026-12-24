// What the signatures of PDFs say, read once a panel needs it.
import type { Signature, SignatureInfo, SignatureKind } from "starlightpdf";
import { openSource, type PdfSource } from "../../desk/source.ts";
import { failedWith, plainly } from "../../library.ts";
import { asSigned, holdsDigest } from "./signed.ts";

/** What became of what was signed. */
export type State = "allowed" | "broken" | "changed" | "damaged" | "disallowed" | "unchanged" | "unknown";

export interface Checked {
  /** Null if it cannot be read. */
  readonly info: SignatureInfo | null;
  readonly state: State;
}

export const STATES: Readonly<Record<State, string>> = {
  allowed: "Changed after signing, only as its certification allows",
  broken: "What was signed has changed",
  changed: "Changed after signing",
  damaged: "The signature itself is damaged",
  disallowed: "Changed after signing, not as allowed",
  unchanged: "Unchanged since signing",
  unknown: "Cannot be checked: it uses something that is not supported yet",
};

export const KINDS: Readonly<Record<SignatureKind, string>> = {
  Approval: "Signature",
  Certification: "Certification",
  CertificationAnnotations: "Certification",
  CertificationForms: "Certification",
  DocumentTimestamp: "Timestamp",
};

function isCertification(info: SignatureInfo): boolean {
  return info.kind.startsWith("Certification");
}

/** What `signature` of `source` is, and what became of what it signs. */
async function stateOf(source: PdfSource, signature: Signature): Promise<Checked> {
  const info = await signature.info();
  const { changes, intact } = await signature.verify();
  if (!intact) {
    // Without a signer nothing in it can be read.
    const signed = info.signer === "" ? null : await asSigned(source, info);
    const damaged = signed === null ? info.signer === "" : await holdsDigest(source.blob, signed);
    return { info, state: damaged ? "damaged" : "broken" };
  }
  if (changes === "Unchanged") {
    return { info, state: "unchanged" };
  }
  // A change may have made it a certification, which then allows nothing.
  const signed = isCertification(info) ? await asSigned(source, info) : null;
  const certified = signed?.intact === true && isCertification(signed.info);
  const as: SignatureInfo = isCertification(info) && !certified ? { ...info, kind: "Approval" } : info;
  if (changes === "Disallowed") {
    return { info: as, state: "disallowed" };
  }
  return { info: as, state: certified ? "allowed" : "changed" };
}

/** What `signature` of `source` is as far as it can be read. */
async function checked(source: PdfSource, signature: Signature): Promise<Checked> {
  try {
    return await stateOf(source, signature);
  } catch (error) {
    const malformed = await failedWith(error, "Malformed");
    if (malformed || (await failedWith(error, "Unsupported"))) {
      return { info: await signature.info().catch(() => null), state: malformed ? "damaged" : "unknown" };
    }
    throw error;
  }
}

async function check(source: PdfSource): Promise<Checked[]> {
  const pdf = await openSource(source);
  try {
    const found: Checked[] = [];
    for await (const signature of pdf.signatures()) {
      found.push(await checked(source, signature));
    }
    return found;
  } finally {
    await pdf.close();
  }
}

class Checker {
  /** Why each PDF that could not be read was not. */
  failed: ReadonlyMap<PdfSource, string> = $state.raw(new Map());
  found: ReadonlyMap<PdfSource, readonly Checked[]> = $state.raw(new Map());

  #wanted: readonly PdfSource[] = [];

  /** Reads those of `sources` not read yet, and forgets all others. */
  async read(sources: readonly PdfSource[]): Promise<void> {
    this.#wanted = sources;
    const known = new Map([...this.found].filter(([source]) => sources.includes(source)));
    const failed = new Map<PdfSource, string>();
    for (const source of sources) {
      if (!known.has(source)) {
        try {
          known.set(source, await check(source));
        } catch (error) {
          failed.set(source, plainly(error));
        }
      }
    }
    // Meanwhile others may have been asked for.
    if (this.#wanted === sources) {
      this.found = known;
      this.failed = failed;
    }
  }
}

export const checker = new Checker();
