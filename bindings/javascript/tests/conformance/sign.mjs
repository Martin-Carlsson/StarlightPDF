// Runs `sign_*` cases (ISO 32000-2:2020, 12.8). JavaScript has no file sink, so after checking a case's arguments
// against the grammar of sign.tsv this only opens the file and calls `prepareSignature` with the case's options on a
// sink in memory: the case gives its expected value when that fails `NotSeekable`, or `CapabilityMissing` without
// signing. Nothing after it runs.
import { integer, oneOf, open, parse, sourceOf } from "../runner.mjs";

/**
 * @import { Environment } from "../runner.mjs"
 * @import { Api, Digest, Document, SignatureKind } from "../api.mts"
 */

/** The certificates without `certificates=`. */
const CHAIN = "tests/corpus/signatures/signer-chain.der";
/** Each `digest=` value. @type {Digest[]} */
const DIGESTS = ["Sha1", "Sha256", "Sha384", "Sha512"];
/** Each `kind=` value. @type {SignatureKind[]} */
const KINDS = ["Approval", "Certification", "CertificationAnnotations", "CertificationForms", "DocumentTimestamp"];
/** Each `read=` value of signatures.tsv that verifies. */
const VERIFIES = ["changes", "intact", "revocation", "trusted"];
/** Each `read=` value of signatures.tsv. */
const READS = [
  "certificates",
  "contact",
  "digest",
  "field",
  "kind",
  "location",
  "reason",
  "signer",
  "signing_time",
  ...VERIFIES,
];
/** The keys of the prepare options. */
const PREPARE = ["certificates", "contact", "digest", "field", "kind", "location", "reason"];
/** The keys of each group of arguments, in the order they come. */
const GROUPS = [
  ["password"],
  ["memory"],
  PREPARE,
  ["finalize"],
  ["gap", "index", "object", "prefix", "read", "roots", "time"],
];
/** Each `finalize=` value. */
const FINALIZES = ["bare", "key", "oversized", "timestamp"];

/** The open options and the prepare options of `options`, failing unless they follow the grammar. @type {(options: string[]) => [Map<string, string>, Map<string, string>]} */
function grammar(options) {
  /** @type {string[][]} */
  const groups = GROUPS.map(() => []);
  let at = 0;
  for (const arg of options) {
    const key = arg.split("=", 1)[0] ?? "";
    const group = GROUPS.findIndex((keys) => keys.includes(key));
    if (group < at) {
      throw new Error(`bad argument '${arg}'`);
    }
    at = group;
    groups[group]?.push(arg);
  }
  const [password = [], memory = [], prepare = [], steps = [], read = []] = groups;
  if (memory.length > 1 || memory.some((arg) => arg !== "memory")) {
    throw new Error("memory takes no value and comes once");
  }
  for (const step of steps) {
    if (step !== "finalize" && !FINALIZES.some((value) => step === `finalize=${value}`)) {
      throw new Error(`bad step '${step}'`);
    }
  }
  const [only] = read;
  const alone = read.length === 1 && only !== undefined && /^(?:prefix|(?:gap|object)=.+)$/u.test(only);
  if (read.length > 0 && !alone) {
    const reading = parse(
      read,
      new Set(["index", "read", "roots", "time"]),
      ["index", "read"],
      [
        ["index", (text) => integer(text)],
        ["read", oneOf(READS)],
      ],
    );
    const verify = VERIFIES.includes(reading.get("read") ?? "");
    if (reading.has("time") !== verify || (!verify && reading.has("roots"))) {
      throw new Error("time= with a verify read only, roots= only with one");
    }
  }
  return [
    parse(password, new Set(["password"]), []),
    parse(
      prepare,
      new Set(PREPARE),
      [],
      [
        ["digest", oneOf(DIGESTS)],
        ["kind", oneOf(KINDS)],
      ],
    ),
  ];
}

/**
 * `expected` when `prepareSignature` on the file first in `args` fails `NotSeekable`, or `CapabilityMissing` without
 * signing; fails on anything else, an error before the call included.
 * @param {Api} api
 * @param {Environment} environment
 * @param {boolean} file
 * @param {string[]} args
 * @param {string} expected
 * @returns {Promise<string>}
 */
export async function sign(api, environment, file, args, expected) {
  const [path, ...options] = args;
  if (path === undefined) {
    throw new Error("takes a path");
  }
  const [opening, given] = grammar(options);
  const code = (await api.capabilities()).includes("Signing") ? "NotSeekable" : "CapabilityMissing";
  const [chain, digest, kind] = [
    given.get("certificates") ?? CHAIN,
    DIGESTS.find((name) => name === given.get("digest")),
    KINDS.find((name) => name === given.get("kind")),
  ];
  /** @type {Document} */
  let document;
  let certificates;
  try {
    certificates = chain === "" ? new Uint8Array() : await environment.bytes(chain);
    const made = await sourceOf(api, environment, file, path);
    if (typeof made === "string") {
      throw new Error(`${made} before prepareSignature`);
    }
    document = await open(api, made, opening);
  } catch (error) {
    if (error instanceof api.PdfError) {
      throw new Error(`${error.code} before prepareSignature`);
    }
    throw error;
  }
  const [contact, field, location, reason] = ["contact", "field", "location", "reason"].map((key) => given.get(key));
  try {
    await document.prepareSignature(await api.Sink.inMemory(), null, {
      certificates,
      ...(contact === undefined ? {} : { contact }),
      ...(field === undefined ? {} : { field }),
      ...(location === undefined ? {} : { location }),
      ...(reason === undefined ? {} : { reason }),
      ...(digest === undefined ? {} : { digest }),
      ...(kind === undefined ? {} : { kind }),
    });
  } catch (error) {
    if (!(error instanceof api.PdfError)) {
      throw error;
    }
    if (error.code === code) {
      return expected;
    }
    throw new Error(`prepareSignature failed ${error.code}, not ${code}`);
  }
  throw new Error(`prepareSignature succeeded, not ${code}`);
}
