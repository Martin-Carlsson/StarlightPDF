//! Signatures through the public API, where the conformance suite cannot reach.

use starlightpdf::{Capability, capabilities};

/// `capabilities` lists `Signing` exactly where it is built in
/// (.architecture-decisions/packaging-capabilities-and-versions.md).
///
/// # Panics
///
/// If the listing of `Signing` differs from the build.
#[test]
fn capabilities_list_signing() {
    assert_eq!(
        capabilities().contains(&Capability::Signing),
        cfg!(feature = "signing"),
        "capabilities"
    );
}
