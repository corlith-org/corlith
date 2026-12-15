//! Package archives: never panics; anything accepted is written strictly inside the
//! destination directory, as regular files only.
#![no_main]

use std::path::Path;

use corlith_plugin::Package;
use libfuzzer_sys::fuzz_target;

fn check_inside(dir: &Path, root: &Path) {
    for entry in std::fs::read_dir(dir).expect("readable") {
        let entry = entry.expect("entry");
        let kind = entry.file_type().expect("file type");
        assert!(!kind.is_symlink(), "link created: {:?}", entry.path());
        let resolved = entry.path().canonicalize().expect("canonical");
        assert!(resolved.starts_with(root), "{resolved:?} escaped {root:?}");
        if kind.is_dir() {
            check_inside(&entry.path(), root);
        }
    }
}

fuzz_target!(|data: &[u8]| {
    let Ok(package) = Package::from_archive(data) else {
        return;
    };
    let scratch = tempfile::tempdir().expect("tempdir");
    let destination = scratch.path().join("dest");
    std::fs::create_dir(&destination).expect("mkdir");
    package
        .write_to(&destination)
        .expect("an accepted package writes");
    let root = destination.canonicalize().expect("canonical");
    check_inside(&destination, &root);
    let siblings = std::fs::read_dir(scratch.path()).expect("readable").count();
    assert_eq!(siblings, 1, "something was written beside the destination");
});
