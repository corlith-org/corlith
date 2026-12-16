//! Embeds the framework's catalogues: every `catalogues/<language>/<scope>/<name>.ftl` becomes
//! one entry of `FRAMEWORK` (`$OUT_DIR/catalogues.rs`), in a stable order. The files are
//! checked when the crate is used (`Interface::framework`) and by its tests, never here.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::{env, fs};

fn sorted_entries(dir: &Path) -> Vec<PathBuf> {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .map(|read| {
            read.filter_map(|entry| entry.ok().map(|entry| entry.path()))
                .collect()
        })
        .unwrap_or_default();
    entries.sort();
    entries
}

fn name_of(path: &Path) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
        .to_owned()
}

fn main() {
    let root = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap_or_default()).join("catalogues");
    println!("cargo:rerun-if-changed={}", root.display());
    let mut out = String::from("pub(crate) static FRAMEWORK: &[crate::catalogue::Source] = &[\n");
    for language in sorted_entries(&root)
        .into_iter()
        .filter(|path| path.is_dir())
    {
        println!("cargo:rerun-if-changed={}", language.display());
        for scope in sorted_entries(&language)
            .into_iter()
            .filter(|path| path.is_dir())
        {
            println!("cargo:rerun-if-changed={}", scope.display());
            for file in sorted_entries(&scope) {
                if file.extension().and_then(|ext| ext.to_str()) != Some("ftl") {
                    continue;
                }
                println!("cargo:rerun-if-changed={}", file.display());
                let stem = file
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .unwrap_or_default();
                let _ = writeln!(
                    out,
                    "    crate::catalogue::Source {{ language: {:?}, scope: {:?}, name: {:?}, text: include_str!({:?}) }},",
                    name_of(&language),
                    name_of(&scope),
                    stem,
                    file.display().to_string(),
                );
            }
        }
    }
    out.push_str("];\n");
    let target = PathBuf::from(env::var("OUT_DIR").unwrap_or_default()).join("catalogues.rs");
    if let Err(error) = fs::write(&target, out) {
        panic!("could not write {}: {error}", target.display());
    }
}
