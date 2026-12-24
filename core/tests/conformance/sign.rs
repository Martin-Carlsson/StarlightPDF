//! The `sign` cases: a signature prepared to a file, signed here with the corpus RSA key, finalized and read back (ISO
//! 32000-2:2020, 12.8).

use core::iter;
use core::sync::atomic::{AtomicU64, Ordering};
use std::fs;
use std::path::{Path, PathBuf};
use std::process;

use starlightpdf::document::Document;
use starlightpdf::output::{FileSinkOptions, MemorySinkOptions, Sink};
use starlightpdf::signatures::{
    Digest, FinalizeSignatureOptions, PrepareSignatureOptions, SignatureKind,
};
use starlightpdf::{ErrorCode, PdfError};

use crate::{
    Case, Failure, Object, ROOT, entry, failed, forms, integer, lookup, open, reopen, resolve,
    sha256, signatures, source, string_bytes, unhex,
};

/// The default `certificates=`: the RSA signer, then its CA.
const CHAIN: &str = "tests/corpus/signatures/signer-chain.der";

/// Files made so far, for unique names.
static COUNTER: AtomicU64 = AtomicU64::new(0);

/// Each `digest=` value.
const DIGESTS: [(Digest, &str); 4] = [
    (Digest::Sha1, "Sha1"),
    (Digest::Sha256, "Sha256"),
    (Digest::Sha384, "Sha384"),
    (Digest::Sha512, "Sha512"),
];

/// The `DigestInfo` before the digest, by digest (RFC 8017, 9.2, note 1).
const DIGEST_INFOS: [(Digest, [u8; 19]); 3] = [
    (
        Digest::Sha256,
        [
            0x30, 0x31, 0x30, 0x0D, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02,
            0x01, 0x05, 0x00, 0x04, 0x20,
        ],
    ),
    (
        Digest::Sha384,
        [
            0x30, 0x41, 0x30, 0x0D, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02,
            0x02, 0x05, 0x00, 0x04, 0x30,
        ],
    ),
    (
        Digest::Sha512,
        [
            0x30, 0x51, 0x30, 0x0D, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02,
            0x03, 0x05, 0x00, 0x04, 0x40,
        ],
    ),
];

/// What the target file holds before the sink writes it.
const KEPT: &[u8] = b"%runner's bytes\n";

/// The RSA signer's key: the modulus, then the private exponent, [`KEY_SIZE`] bytes each, big-endian.
const KEY: &str = "tests/corpus/signatures/signer-key.bin";

/// Bytes of each half of [`KEY`].
const KEY_SIZE: usize = 256;

/// Each `kind=` value.
const KINDS: [(SignatureKind, &str); 5] = [
    (SignatureKind::Approval, "Approval"),
    (SignatureKind::Certification, "Certification"),
    (
        SignatureKind::CertificationAnnotations,
        "CertificationAnnotations",
    ),
    (SignatureKind::CertificationForms, "CertificationForms"),
    (SignatureKind::DocumentTimestamp, "DocumentTimestamp"),
];

/// Bytes of the timestamp of `finalize=oversized`: 1 MiB.
const OVERSIZED: usize = 0x0010_0000;

/// SHA-384's and SHA-512's round constants (FIPS 180-4, 4.2.3).
const ROUNDS: [u64; 80] = [
    0x428A_2F98_D728_AE22,
    0x7137_4491_23EF_65CD,
    0xB5C0_FBCF_EC4D_3B2F,
    0xE9B5_DBA5_8189_DBBC,
    0x3956_C25B_F348_B538,
    0x59F1_11F1_B605_D019,
    0x923F_82A4_AF19_4F9B,
    0xAB1C_5ED5_DA6D_8118,
    0xD807_AA98_A303_0242,
    0x1283_5B01_4570_6FBE,
    0x2431_85BE_4EE4_B28C,
    0x550C_7DC3_D5FF_B4E2,
    0x72BE_5D74_F27B_896F,
    0x80DE_B1FE_3B16_96B1,
    0x9BDC_06A7_25C7_1235,
    0xC19B_F174_CF69_2694,
    0xE49B_69C1_9EF1_4AD2,
    0xEFBE_4786_384F_25E3,
    0x0FC1_9DC6_8B8C_D5B5,
    0x240C_A1CC_77AC_9C65,
    0x2DE9_2C6F_592B_0275,
    0x4A74_84AA_6EA6_E483,
    0x5CB0_A9DC_BD41_FBD4,
    0x76F9_88DA_8311_53B5,
    0x983E_5152_EE66_DFAB,
    0xA831_C66D_2DB4_3210,
    0xB003_27C8_98FB_213F,
    0xBF59_7FC7_BEEF_0EE4,
    0xC6E0_0BF3_3DA8_8FC2,
    0xD5A7_9147_930A_A725,
    0x06CA_6351_E003_826F,
    0x1429_2967_0A0E_6E70,
    0x27B7_0A85_46D2_2FFC,
    0x2E1B_2138_5C26_C926,
    0x4D2C_6DFC_5AC4_2AED,
    0x5338_0D13_9D95_B3DF,
    0x650A_7354_8BAF_63DE,
    0x766A_0ABB_3C77_B2A8,
    0x81C2_C92E_47ED_AEE6,
    0x9272_2C85_1482_353B,
    0xA2BF_E8A1_4CF1_0364,
    0xA81A_664B_BC42_3001,
    0xC24B_8B70_D0F8_9791,
    0xC76C_51A3_0654_BE30,
    0xD192_E819_D6EF_5218,
    0xD699_0624_5565_A910,
    0xF40E_3585_5771_202A,
    0x106A_A070_32BB_D1B8,
    0x19A4_C116_B8D2_D0C8,
    0x1E37_6C08_5141_AB53,
    0x2748_774C_DF8E_EB99,
    0x34B0_BCB5_E19B_48A8,
    0x391C_0CB3_C5C9_5A63,
    0x4ED8_AA4A_E341_8ACB,
    0x5B9C_CA4F_7763_E373,
    0x682E_6FF3_D6B2_B8A3,
    0x748F_82EE_5DEF_B2FC,
    0x78A5_636F_4317_2F60,
    0x84C8_7814_A1F0_AB72,
    0x8CC7_0208_1A64_39EC,
    0x90BE_FFFA_2363_1E28,
    0xA450_6CEB_DE82_BDE9,
    0xBEF9_A3F7_B2C6_7915,
    0xC671_78F2_E372_532B,
    0xCA27_3ECE_EA26_619C,
    0xD186_B8C7_21C0_C207,
    0xEADA_7DD6_CDE0_EB1E,
    0xF57D_4F7F_EE6E_D178,
    0x06F0_67AA_7217_6FBA,
    0x0A63_7DC5_A2C8_98A6,
    0x113F_9804_BEF9_0DAE,
    0x1B71_0B35_131C_471B,
    0x28DB_77F5_2304_7D84,
    0x32CA_AB7B_40C7_2493,
    0x3C9E_BE0A_15C9_BEBC,
    0x431D_67C4_9C10_0D4C,
    0x4CC5_D4BE_CB3E_42B6,
    0x597F_299C_FC65_7E2A,
    0x5FCB_6FAB_3AD6_FAEC,
    0x6C44_198C_4A47_5817,
];

/// SHA-384's initial hash value (FIPS 180-4, 5.3.4).
const SHA384_START: [u64; 8] = [
    0xCBBB_9D5D_C105_9ED8,
    0x629A_292A_367C_D507,
    0x9159_015A_3070_DD17,
    0x152F_ECD8_F70E_5939,
    0x6733_2667_FFC0_0B31,
    0x8EB4_4A87_6858_1511,
    0xDB0C_2E0D_64F9_8FA7,
    0x47B5_481D_BEFA_4FA4,
];

/// SHA-512's initial hash value (FIPS 180-4, 5.3.5).
const SHA512_START: [u64; 8] = [
    0x6A09_E667_F3BC_C908,
    0xBB67_AE85_84CA_A73B,
    0x3C6E_F372_FE94_F82B,
    0xA54F_F53A_5F1D_36F1,
    0x510E_527F_ADE6_82D1,
    0x9B05_688C_2B3E_6C1F,
    0x1F83_D9AB_FB41_BD6B,
    0x5BE0_CD19_137E_2179,
];

/// The DER of the OBJECT IDENTIFIER id-signedData, 1.2.840.113549.1.7.2 (RFC 5652, 5.1).
const SIGNED_DATA: [u8; 11] = [
    0x06, 0x09, 0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x07, 0x02,
];

/// The timestamp of `finalize=timestamp`, an RFC 3161 `TimeStampToken`.
const TOKEN: &str = "tests/corpus/signatures/token.tst";

/// A `finalize` step.
#[derive(Clone, Copy)]
enum Finalize {
    /// `finalize=bare`: neither signature nor private key.
    Bare,
    /// `finalize=key`: the key file as private key, no signature.
    Key,
    /// `finalize=oversized`: the signature and [`OVERSIZED`] zero bytes of timestamp.
    Oversized,
    /// `finalize`: the signature.
    Signed,
    /// `finalize=timestamp`: the signature and [`TOKEN`].
    Timestamp,
}

/// What a sign case reads of the file written.
enum Read {
    /// `gap=<path>`: the bytes the `ByteRange` of the signature dictionary at the path leaves out.
    Gap(String),
    /// `object=<path>`: what the path reaches from the catalog.
    Object(String),
    /// `prefix`: whether the file begins with the source's bytes.
    Prefix,
    /// `index=`, `read=`, `time=`, `roots=`: a read of a signatures case.
    Signatures(Vec<String>),
}

/// What a sign case asks.
#[derive(Default)]
struct Request {
    /// The open options: `password=`.
    case: Case,
    /// `certificates=`: the corpus file of the chain; empty: none.
    chain: String,
    /// `memory`.
    memory: bool,
    /// The prepare options but the certificates.
    options: PrepareSignatureOptions,
    /// The read, last; `None` lists the signed fields.
    read: Option<Read>,
    /// The steps, in order.
    steps: Vec<Finalize>,
}

/// `value` less `modulus`, when it is less.
fn below(value: &[u32], modulus: &[u32]) -> bool {
    let (low, high) = value
        .split_at_checked(modulus.len())
        .unwrap_or((value, &[]));
    if high.iter().any(|&limb| limb != 0) {
        return false;
    }
    for (&mine, &theirs) in low.iter().rev().zip(modulus.iter().rev()) {
        if mine != theirs {
            return mine < theirs;
        }
    }
    false
}

/// `limbs`, least significant first, as `size` big-endian bytes.
fn bytes(limbs: &[u32], size: usize) -> Vec<u8> {
    let all: Vec<u8> = limbs
        .iter()
        .rev()
        .flat_map(|&limb| {
            (0_u32..4).rev().map(move |at| {
                u8::try_from(limb.wrapping_shr(at.wrapping_mul(8)) & 0xFF).unwrap_or(0)
            })
        })
        .collect();
    all.get(all.len().saturating_sub(size)..)
        .map_or_else(Vec::new, <[u8]>::to_vec)
}

/// Runs the sign case `args` give on the file at `relative`.
///
/// A library error is its code, followed by ` changed` when the target file differs from before the failed call.
/// Without signing, `expected` once `prepare_signature` fails `CapabilityMissing`.
///
/// # Errors
///
/// For a bad argument, an unreadable file or a case failure; without signing, any library error before
/// `prepare_signature`.
pub(crate) fn call(
    operation: &str,
    file: bool,
    relative: &str,
    args: &[&str],
    expected: &str,
) -> Result<String, String> {
    let request = parsed(args).ok_or_else(|| format!("{operation}: bad arguments"))?;
    let target = PathBuf::from(format!(
        "{}/sign-{}-{}.pdf",
        env!("CARGO_TARGET_TMPDIR"),
        process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let result = performed(file, relative, &request, &target, expected);
    let removed = fs::remove_file(&target);
    match result {
        Ok(value) => removed
            .map(|()| value)
            .map_err(|err| format!("{operation}: {}: {err}", target.display())),
        Err(Failure::Pdf(error)) if !cfg!(feature = "signing") => Err(format!(
            "{operation}: {} before prepare_signature",
            error.code().name()
        )),
        Err(Failure::Pdf(error)) => Ok(failed(&error, expected)),
        Err(Failure::Case(why)) => Err(format!("{operation}: {why}")),
    }
}

/// The bytes of the file at `path`, from the repository root or absolute.
///
/// # Errors
///
/// A case failure when it cannot be read.
fn contents(path: &Path) -> Result<Vec<u8>, Failure> {
    fs::read(Path::new(ROOT).join(path))
        .map_err(|err| Failure::Case(format!("{}: {err}", path.display())))
}

/// `value` doubled modulo `modulus`, `value` below it and a limb longer.
fn double(value: &mut [u32], modulus: &[u32]) {
    let mut carry = 0_u32;
    for limb in &mut *value {
        let next = limb.wrapping_shr(u32::BITS.wrapping_sub(1));
        *limb = limb.wrapping_shl(1) | carry;
        carry = next;
    }
    if !below(value, modulus) {
        subtract(value, modulus);
    }
}

/// The code of `error`, as a case gives it, followed by ` changed` when the file at `target` no longer holds
/// `before`.
///
/// # Errors
///
/// A case failure when the file cannot be read.
fn failure(
    error: &PdfError,
    target: &Path,
    before: &[u8],
    expected: &str,
) -> Result<String, Failure> {
    if contents(target)? == before {
        Ok(failed(error, expected))
    } else {
        Ok(format!("{} changed", error.code().name()))
    }
}

/// The finalize step `value` names.
fn finalize(value: Option<&str>) -> Option<Finalize> {
    match value {
        None => Some(Finalize::Signed),
        Some("bare") => Some(Finalize::Bare),
        Some("key") => Some(Finalize::Key),
        Some("oversized") => Some(Finalize::Oversized),
        Some("timestamp") => Some(Finalize::Timestamp),
        Some(_) => None,
    }
}

/// What a `gap=` read shows of the signature dictionary at `path` in `document`, whose file is `written`.
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure if the path or `ByteRange` is missing.
fn gap(document: &Document, path: &str, written: &[u8]) -> Result<String, Failure> {
    let dictionary = resolve(document, forms::walk(document, path)?)?;
    let Object::Array(items) = resolve(document, entry(dictionary, "ByteRange"))? else {
        return Ok(String::from("bad-range"));
    };
    let mut numbers = Vec::new();
    for item in items {
        match resolve(document, Some(item))? {
            Object::Other(token) => numbers.push(integer::<usize>(&token)),
            Object::Array(_) | Object::Dictionary(_) | Object::Name(_) | Object::Reference(_) => {
                numbers.push(None);
            }
        }
    }
    let &[Some(0), Some(start), Some(end), Some(rest)] = numbers.as_slice() else {
        return Ok(String::from("bad-range"));
    };
    if start == 0 || start >= end || end.checked_add(rest) != Some(written.len()) {
        return Ok(String::from("bad-range"));
    }
    let Some(token) = written
        .get(start..end)
        .and_then(|left| String::from_utf8(left.to_vec()).ok())
        .filter(|text| {
            text.strip_prefix('<')
                .and_then(|inner| inner.strip_suffix('>'))
                .is_some_and(|inner| {
                    inner.chars().all(|character| {
                        character.is_ascii_hexdigit() || character.is_ascii_whitespace()
                    })
                })
        })
    else {
        return Ok(String::from("not-a-string"));
    };
    let value = string_bytes(&token)?;
    Ok(String::from(if value.iter().all(|&byte| byte == 0) {
        "zeros"
    } else if signed_data(&value) {
        "signed-data"
    } else {
        "other"
    }))
}

/// The digest of `data` under `digest`; `None` for one the runner cannot sign with.
fn hashed(digest: Digest, data: &[u8]) -> Option<Vec<u8>> {
    if digest == Digest::Sha256 {
        unhex(&sha256(data))
    } else if digest == Digest::Sha384 {
        Some(wide(data, SHA384_START, 48))
    } else if digest == Digest::Sha512 {
        Some(wide(data, SHA512_START, 64))
    } else {
        None
    }
}

/// `bytes`, big-endian, as `count` limbs, least significant first.
fn limbs(bytes: &[u8], count: usize) -> Vec<u32> {
    let mut out: Vec<u32> = bytes
        .rchunks(4)
        .map(|chunk| {
            chunk
                .iter()
                .fold(0_u32, |acc, &byte| acc.wrapping_shl(8) | u32::from(byte))
        })
        .collect();
    out.resize(count, 0);
    out
}

/// `left` times `right` over 2^(32·n) modulo `modulus`, of n limbs (Montgomery multiplication).
///
/// All are below `modulus`; `inverse` is the negated inverse of its lowest limb. Operands are scanned coarsely
/// integrated.
fn multiply(left: &[u32], right: &[u32], modulus: &[u32], inverse: u32) -> Vec<u32> {
    let mut sum = vec![0_u32; modulus.len().saturating_add(2)];
    for &digit in right {
        plus_product(&mut sum, left, digit);
        let factor = sum.first().copied().unwrap_or(0).wrapping_mul(inverse);
        plus_product(&mut sum, modulus, factor);
        sum.rotate_left(1);
    }
    if !below(&sum, modulus) {
        subtract(&mut sum, modulus);
    }
    sum.truncate(modulus.len());
    sum
}

/// The request `args` give; `None` for a bad one.
fn parsed(args: &[&str]) -> Option<Request> {
    let mut request = Request {
        chain: String::from(CHAIN),
        ..Request::default()
    };
    // 0 options, 1 steps, 2 a signatures read, 3 another read.
    let mut stage = 0_u8;
    let mut reads = Vec::new();
    for &arg in args {
        let (key, value) = arg
            .split_once('=')
            .map_or((arg, None), |(head, tail)| (head, Some(tail)));
        match (key, value) {
            ("password", Some(text)) if stage == 0 => text.clone_into(&mut request.case.password),
            ("memory", None) if stage == 0 && !request.memory => request.memory = true,
            ("certificates", Some(path)) if stage == 0 => path.clone_into(&mut request.chain),
            ("digest", Some(name)) if stage == 0 => {
                request.options.digest = lookup(&DIGESTS, name)?;
            }
            ("field", Some(name)) if stage == 0 => name.clone_into(&mut request.options.field),
            ("kind", Some(name)) if stage == 0 => {
                request.options.kind = lookup(&KINDS, name)?;
            }
            ("reason", Some(text)) if stage == 0 => text.clone_into(&mut request.options.reason),
            ("location", Some(text)) if stage == 0 => {
                text.clone_into(&mut request.options.location);
            }
            ("contact", Some(text)) if stage == 0 => text.clone_into(&mut request.options.contact),
            ("finalize", step) if stage <= 1 => {
                stage = 1;
                request.steps.push(finalize(step)?);
            }
            ("index" | "read" | "time" | "roots", Some(_)) if stage <= 2 => {
                stage = 2;
                reads.push(String::from(arg));
            }
            ("object", Some(path)) if stage <= 1 && !path.is_empty() => {
                stage = 3;
                request.read = Some(Read::Object(String::from(path)));
            }
            ("gap", Some(path)) if stage <= 1 && !path.is_empty() => {
                stage = 3;
                request.read = Some(Read::Gap(String::from(path)));
            }
            ("prefix", None) if stage <= 1 => {
                stage = 3;
                request.read = Some(Read::Prefix);
            }
            _ => return None,
        }
    }
    if stage == 2 {
        request.read = Some(Read::Signatures(reads));
    }
    Some(request)
}

/// Prepares, signs and finalizes as `request` says on the file at `relative`, the sink over `target`, and reads what
/// it says.
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure if a file cannot be read or written, or without
/// signing `prepare_signature` does not fail `CapabilityMissing`.
fn performed(
    file: bool,
    relative: &str,
    request: &Request,
    target: &Path,
    expected: &str,
) -> Result<String, Failure> {
    let document = open(
        &source(relative, file).map_err(Failure::Case)??,
        &request.case,
    )?;
    let mut options = request.options.clone();
    if !request.chain.is_empty() {
        options.certificates = contents(Path::new(&request.chain))?;
    }
    fs::write(target, KEPT).map_err(|err| Failure::Case(format!("{}: {err}", target.display())))?;
    let sink = if request.memory {
        Sink::in_memory(&MemorySinkOptions::default())?
    } else {
        let mut over = FileSinkOptions::default();
        over.file = target.to_path_buf();
        Sink::from_file(&over)?
    };
    let prepared = document.prepare_signature(&sink, None, &options);
    if !cfg!(feature = "signing") {
        let code = prepared.err().map(|error| error.code());
        return if code == Some(ErrorCode::CapabilityMissing) {
            Ok(String::from(expected))
        } else {
            Err(Failure::Case(format!(
                "prepare_signature: {} without signing, not CapabilityMissing",
                code.map_or("ok", ErrorCode::name)
            )))
        };
    }
    let pending = match prepared {
        Ok(pending) => pending,
        Err(error) => return failure(&error, target, KEPT, expected),
    };
    for &step in &request.steps {
        let before = contents(target)?;
        let mut finalizing = FinalizeSignatureOptions::default();
        match step {
            Finalize::Bare => {}
            Finalize::Key => finalizing.private_key = contents(Path::new(KEY))?,
            Finalize::Oversized | Finalize::Signed | Finalize::Timestamp => {
                finalizing.signature = signed(options.digest, &pending.to_sign()?)?;
                if matches!(step, Finalize::Oversized) {
                    finalizing.timestamp = vec![0; OVERSIZED];
                } else if matches!(step, Finalize::Timestamp) {
                    finalizing.timestamp = contents(Path::new(TOKEN))?;
                } else {
                    // A signature alone.
                }
            }
        }
        if let Err(error) = pending.finalize(&finalizing) {
            return failure(&error, target, &before, expected);
        }
    }
    let written = contents(target)?;
    let reopened = reopen(written.clone(), &request.case)?;
    match request.read {
        None => signatures::read(&reopened, &[], expected),
        Some(Read::Signatures(ref args)) => signatures::read(
            &reopened,
            &args.iter().map(String::as_str).collect::<Vec<&str>>(),
            expected,
        ),
        Some(Read::Object(ref path)) => forms::object(&reopened, path),
        Some(Read::Gap(ref path)) => gap(&reopened, path, &written),
        Some(Read::Prefix) => Ok(written
            .starts_with(&contents(Path::new(relative))?)
            .to_string()),
    }
}

/// Adds `factors` times `digit` to `sum`, which is long enough to hold the result.
fn plus_product(sum: &mut [u32], factors: &[u32], digit: u32) {
    let mut carry = 0_u64;
    for (at, slot) in sum.iter_mut().enumerate() {
        let factor = factors.get(at).copied().unwrap_or(0);
        // At most (2^32 - 1) + (2^32 - 1)^2 + (2^32 - 1) = 2^64 - 1: never wraps.
        let total = u64::from(*slot)
            .wrapping_add(u64::from(factor).wrapping_mul(u64::from(digit)))
            .wrapping_add(carry);
        *slot = u32::try_from(total & u64::from(u32::MAX)).unwrap_or(0);
        carry = total.wrapping_shr(u32::BITS);
    }
}

/// `base` to the power `exponent` modulo `modulus`, odd and over `base`, all big-endian and the result as long as
/// `modulus`; `None` otherwise. Not constant-time: the key is a test key.
fn power(base: &[u8], exponent: &[u8], modulus: &[u8]) -> Option<Vec<u8>> {
    let count = modulus.len().div_ceil(4);
    let wide_modulus = limbs(modulus, count);
    let low = *wide_modulus.first()?;
    let wide_base = limbs(base, count);
    if low.trailing_zeros() != 0 || base.len() > modulus.len() || !below(&wide_base, &wide_modulus)
    {
        return None;
    }
    // Newton's iteration doubles the bits of the inverse right each time, from 1 (Hensel lifting).
    let mut inverse = 1_u32;
    for _ in 0_u8..5 {
        inverse = inverse.wrapping_mul(2_u32.wrapping_sub(low.wrapping_mul(inverse)));
    }
    let negated = inverse.wrapping_neg();
    // 2^(64·count) modulo `modulus`, by doubling 1.
    let mut square = vec![0_u32; count.checked_add(1)?];
    *square.first_mut()? = 1;
    for _ in 0..count.checked_mul(64)? {
        double(&mut square, &wide_modulus);
    }
    square.truncate(count);
    let mut one = vec![0_u32; count];
    *one.first_mut()? = 1;
    let times = |left: &[u32], right: &[u32]| multiply(left, right, &wide_modulus, negated);
    let lifted = times(&wide_base, &square);
    let mut accumulated = times(&one, &square);
    for &byte in exponent {
        for shift in (0_u8..8).rev() {
            accumulated = times(&accumulated, &accumulated);
            if byte.wrapping_shr(u32::from(shift)) & 1 == 1 {
                accumulated = times(&accumulated, &lifted);
            }
        }
    }
    Some(bytes(&times(&accumulated, &one), modulus.len()))
}

/// The RSASSA-PKCS1-v1_5 signature of `message` under `digest` by the key in [`KEY`] (RFC 8017, 8.2.1, 9.2).
///
/// # Errors
///
/// A case failure if the key cannot be read or `digest` is not SHA-256, SHA-384 or SHA-512.
fn signed(digest: Digest, message: &[u8]) -> Result<Vec<u8>, Failure> {
    let key = contents(Path::new(KEY))?;
    let (modulus, exponent) = key
        .split_at_checked(KEY_SIZE)
        .ok_or_else(|| Failure::Case(format!("{KEY} is short")))?;
    let unknown = || Failure::Case(format!("no signer for {}", digest.name()));
    let mut info = DIGEST_INFOS
        .iter()
        .find(|pair| pair.0 == digest)
        .ok_or_else(unknown)?
        .1
        .to_vec();
    info.extend(hashed(digest, message).ok_or_else(unknown)?);
    let padding = modulus
        .len()
        .checked_sub(info.len())
        .and_then(|left| left.checked_sub(3))
        .ok_or_else(|| Failure::Case(String::from("the key is too short")))?;
    let mut encoded = vec![0, 1];
    encoded.extend(iter::repeat_n(0xFF, padding));
    encoded.push(0);
    encoded.extend(info);
    power(&encoded, exponent, modulus).ok_or_else(|| Failure::Case(format!("{KEY} is no RSA key")))
}

/// Whether `value` begins a DER `ContentInfo` of `SignedData` (RFC 5652, 3, 5.1).
fn signed_data(value: &[u8]) -> bool {
    let Some((&0x30, rest)) = value.split_first() else {
        return false;
    };
    let Some((&length, after)) = rest.split_first() else {
        return false;
    };
    let skipped = if length < 0x80 {
        0
    } else {
        usize::from(length & 0x7F)
    };
    after
        .get(skipped..)
        .is_some_and(|inner| inner.starts_with(&SIGNED_DATA))
}

/// `value` less `modulus`, `value` not below it.
fn subtract(value: &mut [u32], modulus: &[u32]) {
    let mut borrow = false;
    for (limb, &other) in value.iter_mut().zip(modulus.iter().chain(iter::repeat(&0))) {
        let (first, under) = limb.overflowing_sub(other);
        let (second, again) = first.overflowing_sub(u32::from(borrow));
        *limb = second;
        borrow = under || again;
    }
}

/// The first `size` bytes of the SHA-512 hash of `data` from `start`: SHA-384 or SHA-512 (FIPS 180-4, 6.4, 6.5).
fn wide(data: &[u8], start: [u64; 8], size: usize) -> Vec<u8> {
    let length = u128::try_from(data.len())
        .unwrap_or(u128::MAX)
        .wrapping_mul(8);
    let mut message = data.to_vec();
    message.push(0x80);
    while !message.len().wrapping_add(16).is_multiple_of(128) {
        message.push(0);
    }
    message.extend(
        (0_u32..16)
            .rev()
            .map(|at| u8::try_from(length.wrapping_shr(at.wrapping_mul(8)) & 0xFF).unwrap_or(0)),
    );
    let mut hash = start;
    for block in message.as_chunks::<128>().0 {
        let mut schedule: Vec<u64> = block
            .as_chunks::<8>()
            .0
            .iter()
            .map(|word| {
                word.iter()
                    .fold(0, |acc: u64, &byte| acc.wrapping_shl(8) | u64::from(byte))
            })
            .collect();
        while schedule.len() < 80 {
            let back = |distance: usize| {
                schedule
                    .len()
                    .checked_sub(distance)
                    .and_then(|at| schedule.get(at))
                    .copied()
                    .unwrap_or(0)
            };
            let (two, fifteen) = (back(2), back(15));
            let next = (two.rotate_right(19) ^ two.rotate_right(61) ^ two.wrapping_shr(6))
                .wrapping_add(back(7))
                .wrapping_add(
                    fifteen.rotate_right(1) ^ fifteen.rotate_right(8) ^ fifteen.wrapping_shr(7),
                )
                .wrapping_add(back(16));
            schedule.push(next);
        }
        let mut state = hash;
        for (&constant, &word) in ROUNDS.iter().zip(&schedule) {
            let [va, vb, vc, vd, ve, vf, vg, vh] = state;
            let first = vh
                .wrapping_add(ve.rotate_right(14) ^ ve.rotate_right(18) ^ ve.rotate_right(41))
                .wrapping_add((ve & vf) ^ (!ve & vg))
                .wrapping_add(constant)
                .wrapping_add(word);
            let second = (va.rotate_right(28) ^ va.rotate_right(34) ^ va.rotate_right(39))
                .wrapping_add((va & vb) ^ (va & vc) ^ (vb & vc));
            state = [
                first.wrapping_add(second),
                va,
                vb,
                vc,
                vd.wrapping_add(first),
                ve,
                vf,
                vg,
            ];
        }
        for (value, add) in hash.iter_mut().zip(state) {
            *value = value.wrapping_add(add);
        }
    }
    hash.iter()
        .flat_map(|&word| {
            (0_u32..8).rev().map(move |at| {
                u8::try_from(word.wrapping_shr(at.wrapping_mul(8)) & 0xFF).unwrap_or(0)
            })
        })
        .take(size)
        .collect()
}
