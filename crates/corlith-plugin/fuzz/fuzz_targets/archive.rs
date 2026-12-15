//! The shared archive reader under a flat, files-only policy (the shape configuration
//! import uses) and an SBOM parse of every accepted file: never panics, and anything
//! accepted satisfies every limit and path rule of the policy.
#![no_main]

use corlith_plugin::archive::{
    ArchivePolicy, EntryKind, check_no_file_is_a_directory, check_segment, read_tar_gz,
};
use corlith_plugin::{ArchiveLimits, Manifest, Sbom};
use libfuzzer_sys::fuzz_target;

const LIMITS: ArchiveLimits = ArchiveLimits {
    max_compressed_bytes: 256 * 1024,
    max_entries: 64,
    max_file_bytes: 64 * 1024,
    max_total_bytes: 256 * 1024,
    max_path_bytes: 100,
    max_depth: 2,
};

fuzz_target!(|data: &[u8]| {
    let policy = ArchivePolicy::new("archive", LIMITS);
    let accept = |path: &str, kind: EntryKind| {
        if kind == EntryKind::File || !path.contains('/') {
            Ok(())
        } else {
            Err("nested directories are not expected".to_owned())
        }
    };
    let Ok(contents) = read_tar_gz(data, &policy, accept) else {
        return;
    };
    assert!(contents.files.len() + contents.directories.len() <= LIMITS.max_entries);
    let total: usize = contents.files.values().map(Vec::len).sum();
    assert!(total as u64 <= LIMITS.max_total_bytes);
    for path in contents.files.keys().chain(&contents.directories) {
        assert!(path.len() <= LIMITS.max_path_bytes);
        assert!(path.split('/').count() <= LIMITS.max_depth);
        assert!(
            path.split('/')
                .all(|segment| check_segment(segment).is_ok()),
            "{path}"
        );
    }
    assert!(check_no_file_is_a_directory(contents.files.keys().map(String::as_str)).is_ok());
    let manifest = Manifest::parse(
        b"id = \"fuzz\"\nname = \"Fuzz\"\nversion = \"1.0.0\"\napi_version = \"0.2\"\n",
    )
    .expect("valid manifest");
    for bytes in contents.files.values() {
        let _ = Sbom::parse(bytes, &manifest);
    }
});
