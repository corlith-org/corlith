//! The crate has exactly one place that marks SQL text as safe (`exec::trusted`) and one
//! place that builds custom SQL expressions (`sql::frag`). This test fails if either
//! escapes; `clippy.toml` enforces the same at lint time.
//!
//! No other crate in the workspace runs SQL directly: the workspace `clippy.toml` bans it
//! at lint time and `no_other_crate_runs_sql_directly` checks every crate's sources.

use std::path::{Path, PathBuf};

fn sources(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("readable source directory") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            sources(&path, found);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            found.push(path);
        }
    }
}

/// `(file, count)` of every source file under `src/` that contains `needle` in code
/// (comment lines are ignored).
fn occurrences(needle: &str) -> Vec<(String, usize)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    sources(&root.join("src"), &mut files);
    let mut hits: Vec<(String, usize)> = files
        .iter()
        .filter_map(|path| {
            let text = std::fs::read_to_string(path).expect("readable source");
            let count = text
                .lines()
                .filter(|line| !line.trim_start().starts_with("//"))
                .map(|line| line.matches(needle).count())
                .sum::<usize>();
            let name = path
                .strip_prefix(root)
                .expect("under the crate")
                .to_string_lossy()
                .replace('\\', "/");
            (count > 0).then_some((name, count))
        })
        .collect();
    hits.sort();
    hits
}

#[test]
fn assert_sql_safe_is_used_only_in_the_exec_module() {
    // One call, in `exec::trusted`, and nothing else (no import, no alias).
    assert_eq!(
        occurrences("AssertSqlSafe"),
        [("src/exec.rs".to_owned(), 1)]
    );
    assert_eq!(
        occurrences("sqlx::AssertSqlSafe(sql)"),
        [("src/exec.rs".to_owned(), 1)]
    );
}

#[test]
fn custom_expressions_are_built_only_by_frag() {
    // `frag` delegates to `frag_with`, which holds the one call.
    assert_eq!(
        occurrences("cust_with_exprs("),
        [("src/sql.rs".to_owned(), 1)]
    );
    for other in ["Expr::cust(", "cust_with_expr(", "cust_with_values("] {
        assert!(occurrences(other).is_empty(), "{other}");
    }
}

#[test]
fn the_lint_configuration_backs_the_test() {
    let config = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("clippy.toml"))
        .expect("clippy.toml");
    for path in [
        "sqlx::AssertSqlSafe",
        "sea_query::Expr::cust",
        "sea_query::Expr::cust_with_values",
        "sea_query::Expr::cust_with_exprs",
    ] {
        assert!(config.contains(&format!("\"{path}\"")), "{path}");
    }
}

/// Every `.rs` file of every workspace crate except this one, and of `xtask`.
fn other_crates_sources() -> Vec<PathBuf> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("the crates directory")
        .to_path_buf();
    let mut files = Vec::new();
    for entry in std::fs::read_dir(&crates).expect("crates") {
        let path = entry.expect("entry").path();
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
        if path.is_dir() && name.as_deref() != Some("corlith-db") {
            for sub in ["src", "tests", "benches", "examples"] {
                if path.join(sub).is_dir() {
                    sources(&path.join(sub), &mut files);
                }
            }
        }
    }
    let xtask = crates.parent().expect("workspace").join("xtask/src");
    if xtask.is_dir() {
        sources(&xtask, &mut files);
    }
    files
}

#[test]
fn no_other_crate_runs_sql_directly() {
    let banned = [
        "sqlx::query",
        "sqlx::raw_sql",
        "raw_sql(",
        "query_as(",
        "query_scalar(",
        "query_with(",
        "AssertSqlSafe",
        "Expr::cust",
        "cust_with_",
    ];
    let mut hits = Vec::new();
    let files = other_crates_sources();
    assert!(files.len() > 50, "found the workspace sources");
    for path in files {
        let text = std::fs::read_to_string(&path).expect("readable source");
        for (number, line) in text.lines().enumerate() {
            if line.trim_start().starts_with("//") {
                continue;
            }
            for needle in banned {
                if line.contains(needle) {
                    hits.push(format!("{}:{}: {needle}", path.display(), number + 1));
                }
            }
        }
    }
    assert!(
        hits.is_empty(),
        "direct SQL outside corlith-db:\n{}",
        hits.join("\n")
    );
}

#[test]
fn the_workspace_lint_configuration_bans_direct_sql() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root");
    let config = std::fs::read_to_string(root.join("clippy.toml")).expect("clippy.toml");
    for path in [
        "sqlx::AssertSqlSafe",
        "sqlx::query",
        "sqlx::query_as",
        "sqlx::query_scalar",
        "sqlx::query_with",
        "sqlx::query_as_with",
        "sqlx::query_scalar_with",
        "sqlx::raw_sql",
        "sea_query::Expr::cust",
        "sea_query::Expr::cust_with_values",
        "sea_query::Expr::cust_with_expr",
        "sea_query::Expr::cust_with_exprs",
    ] {
        assert!(config.contains(&format!("\"{path}\"")), "{path}");
    }
    // Only the db crate replaces the workspace configuration.
    for entry in std::fs::read_dir(root.join("crates")).expect("crates") {
        let dir = entry.expect("entry").path();
        if dir.join("clippy.toml").exists() {
            assert!(
                dir.ends_with("corlith-db"),
                "{} overrides the ban",
                dir.display()
            );
        }
    }
}
