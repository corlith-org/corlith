//! Signature verification: the input is a list of byte edits applied to a validly signed
//! package archive. Whatever the edits, a package that still verifies as trusted must have
//! exactly the signed contents.
#![no_main]

use std::sync::OnceLock;

use corlith_plugin::{Package, Verification, generate_keypair};
use libfuzzer_sys::fuzz_target;

const MANIFEST: &str =
    "id = \"fuzz\"\nname = \"Fuzz\"\nversion = \"1.0.0\"\napi_version = \"0.2\"\n";

struct Signed {
    archive: Vec<u8>,
    package: Package,
    trusted: Vec<String>,
}

fn signed() -> &'static Signed {
    static SIGNED: OnceLock<Signed> = OnceLock::new();
    SIGNED.get_or_init(|| {
        let (key, public) = generate_keypair();
        let mut package = Package::new(MANIFEST.as_bytes().to_vec(), b"\0asm-component".to_vec())
            .expect("valid package");
        package.sign(&key);
        Signed {
            archive: package.to_archive().expect("packs"),
            package,
            trusted: vec![public],
        }
    })
}

fuzz_target!(|edits: &[u8]| {
    let signed = signed();
    let mut archive = signed.archive.clone();
    // Each edit is (position high, position low, xor mask).
    for edit in edits.chunks_exact(3) {
        let position = usize::from(u16::from_be_bytes([edit[0], edit[1]])) % archive.len();
        archive[position] ^= edit[2];
    }
    let Ok(parsed) = Package::from_archive(&archive) else {
        return;
    };
    match parsed.verify(&signed.trusted) {
        Verification::Trusted { .. } => {
            assert_eq!(parsed.manifest_bytes(), signed.package.manifest_bytes());
            assert_eq!(parsed.component(), signed.package.component());
            assert_eq!(parsed.assets(), signed.package.assets());
        }
        Verification::Unsigned
        | Verification::UntrustedKey { .. }
        | Verification::Invalid { .. } => {}
    }
});
