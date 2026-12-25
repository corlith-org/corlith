//! The frontend's modules that the server names, held to the frontend as it is built. A name the
//! build does not have cannot be seen in the server's own code: its pages only lose their styles.
//!
//! Needs `public/build` (`npm run build` in `frontend/`), so it is ignored unless asked for;
//! `cargo xtask ci` and `cargo xtask perf` run it after their build.

use std::path::{Path, PathBuf};

use corlith_http::vite::Vite;

const ENTRY: &str = "src/main.tsx";

fn rust_files(folder: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(folder).expect("a folder of sources") {
        let path = entry.expect("an entry").path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|ending| ending == "rs") {
            out.push(path);
        }
    }
}

/// The frontend modules written in `source` as a text of their own, its unit tests left out.
fn modules_in(source: &str) -> Vec<String> {
    let code = source
        .split("#[cfg(test)]\nmod ")
        .next()
        .unwrap_or_default();
    code.split('"')
        .filter(|text| text.starts_with("src/"))
        .filter(|text| text.ends_with(".tsx") || text.ends_with(".ts"))
        .filter(|text| !text.contains(char::is_whitespace))
        .map(str::to_owned)
        .collect()
}

#[test]
#[ignore = "needs the built frontend (public/build)"]
fn every_module_the_server_names_is_in_the_built_frontend_with_its_styles() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let manifest = std::fs::read(root.join("public/build/.vite/manifest.json"))
        .expect("the built frontend: run `npm run build` in frontend/");
    let vite = Vite::from_manifest(&manifest, "/build").expect("a manifest");
    let entry = vite.tags(ENTRY, None).expect("the entry is in the build");

    let mut files = Vec::new();
    for krate in std::fs::read_dir(root.join("crates")).expect("the crates") {
        let source = krate.expect("a crate").path().join("src");
        if source.is_dir() {
            rust_files(&source, &mut files);
        }
    }
    let mut modules: Vec<String> = files
        .iter()
        .flat_map(|file| modules_in(&std::fs::read_to_string(file).expect("a source")))
        .collect();
    modules.sort();
    modules.dedup();
    // The search itself works: these two are named today.
    for known in [ENTRY, "src/components/UiDocumentView.tsx"] {
        assert!(modules.iter().any(|module| module == known), "{modules:?}");
    }
    for module in modules.iter().filter(|module| *module != ENTRY) {
        assert!(
            root.join("frontend").join(module).is_file(),
            "{module} is not a file of the frontend"
        );
        let own: Vec<String> = vite
            .styles(module)
            .into_iter()
            .filter(|href| !entry.contains(href.as_str()))
            .collect();
        assert!(!own.is_empty(), "the build has no styles for {module}");
    }
}
