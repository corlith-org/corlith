//! The plugin interface stability contract (`docs/plugins/interface-stability.md`), as far
//! as files can show it: frozen versions never change, the SDK ships exactly the current
//! interface, and the versions in the WIT files, the host and the manifest gate agree.

use std::path::{Path, PathBuf};

use corlith_plugin::InterfaceVersion;
use corlith_plugin::manifest::SUPPORTED_API_VERSIONS;
use sha2::{Digest, Sha256};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(relative: &str) -> Vec<u8> {
    let path = repo().join(relative);
    std::fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// SHA-256 of each frozen interface file. A frozen file is never edited: if this test
/// fails, revert the change to the frozen file (and make it in `wit/plugin.wit` instead).
const FROZEN: &[(&str, &str)] = &[
    (
        "wit/frozen/plugin@0.1.0.wit",
        "3a302fa6e658b6f600fb60f473a2210f588e6af85d70dec329024c467b53e49c",
    ),
    (
        "wit/frozen/plugin@0.2.0.wit",
        "981d831edb74721e7f25ddede5a175f664e24b7ea2db59ab88099269f1c679a5",
    ),
];

#[test]
fn frozen_interfaces_never_change() {
    for (file, digest) in FROZEN {
        assert_eq!(
            hex::encode(Sha256::digest(read(file))),
            *digest,
            "{file} was edited; frozen interface versions must never change"
        );
    }
}

#[test]
fn the_sdk_ships_exactly_the_current_interface() {
    assert!(
        read("sdk/corlith-plugin-sdk/wit/plugin.wit") == read("wit/plugin.wit"),
        "sdk/corlith-plugin-sdk/wit/plugin.wit differs from wit/plugin.wit: copy it over \
         (the SDK must stay self-contained and identical to the host's interface)"
    );
}

fn package_line(relative: &str) -> String {
    String::from_utf8(read(relative))
        .expect("utf-8")
        .lines()
        .find_map(|line| {
            line.strip_prefix("package ")?
                .strip_suffix(';')
                .map(str::to_owned)
        })
        .unwrap_or_else(|| panic!("{relative} declares no package"))
}

#[test]
fn every_supported_version_has_its_wit_and_the_versions_agree() {
    assert_eq!(
        package_line("wit/plugin.wit"),
        InterfaceVersion::CURRENT.wit_package()
    );
    for version in InterfaceVersion::SUPPORTED {
        if *version == InterfaceVersion::CURRENT {
            continue;
        }
        let file = format!(
            "wit/frozen/plugin@{}.wit",
            version.wit_package().rsplit_once('@').expect("versioned").1
        );
        assert_eq!(package_line(&file), version.wit_package(), "{file}");
        assert!(
            FROZEN.iter().any(|(frozen, _)| *frozen == file),
            "{file} has no pinned hash"
        );
    }
    let api_versions: Vec<&str> = InterfaceVersion::SUPPORTED
        .iter()
        .map(|version| version.api_version())
        .collect();
    assert_eq!(api_versions, SUPPORTED_API_VERSIONS);
    // The current version is never deprecated; every older supported one is.
    for version in InterfaceVersion::SUPPORTED {
        assert_eq!(
            version.deprecation().is_some(),
            *version != InterfaceVersion::CURRENT,
            "{version}"
        );
    }
}

#[test]
fn the_example_guests_declare_the_version_they_are_built_against() {
    for (guest, expected) in [
        ("hello", InterfaceVersion::CURRENT),
        ("hostile", InterfaceVersion::CURRENT),
        ("previous", InterfaceVersion::V0_2),
        ("legacy", InterfaceVersion::V0_1),
    ] {
        let manifest = corlith_plugin::Manifest::parse(&read(&format!(
            "examples/plugins/{guest}/plugin.toml"
        )))
        .expect("example manifest");
        assert_eq!(
            manifest.interface().expect("supported"),
            expected,
            "{guest}"
        );
    }
}
