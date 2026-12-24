// Runs `signatures_*` cases: the signed fields, or one value of a signature's info or verification (ISO 32000-2:2020,
// 12.8).
import { integer, oneOf, open, parse, sha256, sourceOf } from "../runner.mjs";

/**
 * @import { Environment } from "../runner.mjs"
 * @import { Api, Document, Signature, SignatureInfo, Verification, VerifyOptions } from "../api.mts"
 */

/** Each `read=` value of `Signature.info` and how it is shown. @type {Map<string, (info: SignatureInfo) => Promise<string>>} */
const INFO = new Map([
  ["certificates", async (info) => (info.certificates.length === 0 ? "" : sha256(info.certificates))],
  ["contact", async (info) => info.contact],
  ["digest", async (info) => info.digest],
  ["field", async (info) => info.field],
  ["kind", async (info) => info.kind],
  ["location", async (info) => info.location],
  ["reason", async (info) => info.reason],
  ["signer", async (info) => info.signer],
  ["signing_time", async (info) => info.signingTime],
]);

/** Most signatures a case lists: past them the library missed the end. */
const MOST = 10_000;

/** Each `read=` value of `Signature.verify` and how it is shown. @type {Map<string, (verified: Verification) => string>} */
const VERIFY = new Map([
  ["changes", (verified) => verified.changes],
  ["intact", (verified) => String(verified.intact)],
  ["revocation", (verified) => verified.revocation],
  ["trusted", (verified) => String(verified.trusted)],
]);

/** `text`, or `none` for empty. @type {(text: string) => string} */
function none(text) {
  return text === "" ? "none" : text;
}

/** The field of each signature of `document`, in order, `,`-separated, or `none`. @type {(document: Document) => Promise<string>} */
async function fields(document) {
  const all = [];
  for await (const signature of document.signatures()) {
    if (all.length === MOST) {
      throw new Error(`more than ${MOST} signatures`);
    }
    all.push((await signature.info()).field);
  }
  return none(all.join(","));
}

/** Signature `index` of `document`, 0-based; undefined past the last. @type {(document: Document, index: number) => Promise<Signature | undefined>} */
async function nth(document, index) {
  let at = 0;
  for await (const signature of document.signatures()) {
    if (at === index) {
      return signature;
    }
    at += 1;
  }
  return undefined;
}

/** `expected` when `verified`, without signing, rejects with `CapabilityMissing`. @type {(api: Api, verified: Promise<Verification>, expected: string) => Promise<string>} */
async function withoutSigning(api, verified, expected) {
  try {
    await verified;
  } catch (error) {
    if (!(error instanceof api.PdfError)) {
      throw error;
    }
    if (error.code === "CapabilityMissing") {
      return expected;
    }
    throw new Error(`${error.code} without signing, not CapabilityMissing`);
  }
  throw new Error("ok without signing, not CapabilityMissing");
}

/**
 * The signatures of the file first in `args`: without `index=` and `read=` their fields, else one value of signature
 * `index=`, as `read=` names. Without signing a verify case passes on `CapabilityMissing`, and fails on any error
 * before `verify`.
 * @param {Api} api
 * @param {Environment} environment
 * @param {boolean} file
 * @param {string[]} args
 * @param {string} expected
 * @returns {Promise<string>}
 */
export async function signatures(api, environment, file, args, expected) {
  const [path, ...options] = args;
  if (path === undefined) {
    throw new Error("takes a path");
  }
  const given = parse(
    options,
    new Set(["index", "read", "roots", "time"]),
    [],
    [
      ["index", (text) => integer(text)],
      ["read", oneOf([...INFO.keys(), ...VERIFY.keys()])],
    ],
  );
  const read = given.get("read");
  const verify = read !== undefined && VERIFY.has(read);
  if (given.has("index") !== (read !== undefined) || given.has("time") !== verify || (!verify && given.has("roots"))) {
    throw new Error("index= and read= go together, time= with a verify read only, roots= only with one");
  }
  const needs = verify && !(await api.capabilities()).includes("Signing");
  /** @type {Signature | undefined} */
  let signature;
  try {
    const made = await sourceOf(api, environment, file, path);
    if (typeof made === "string") {
      if (needs) {
        throw new Error(`${made} before verify`);
      }
      return made;
    }
    const document = await open(api, made, new Map());
    if (read === undefined) {
      return await fields(document);
    }
    signature = await nth(document, integer(given.get("index")));
  } catch (error) {
    if (needs && error instanceof api.PdfError) {
      throw new Error(`${error.code} before verify`);
    }
    throw error;
  }
  if (signature === undefined) {
    throw new Error(`no signature ${given.get("index")}`);
  }
  const info = INFO.get(read);
  if (info !== undefined) {
    return none(await info(await signature.info()));
  }
  const shown = VERIFY.get(read);
  const roots = given.get("roots");
  if (shown === undefined) {
    throw new Error(`bad read '${read}'`);
  }
  /** @type {VerifyOptions} */
  const verifying = {
    time: given.get("time") ?? "",
    ...(roots === undefined ? {} : { roots: await environment.bytes(roots) }),
  };
  return needs ? withoutSigning(api, signature.verify(verifying), expected) : shown(await signature.verify(verifying));
}
