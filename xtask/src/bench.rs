//! `cargo xtask bench` and `cargo xtask perf`: what pages and requests cost, held against
//! `xtask/perf/budget.toml`.
//!
//! What fails is what does not depend on the machine: bytes, and statements sent to the database.
//! Times are printed, and never fail.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;
use std::process::Command;

use serde::Deserialize;

use crate::{DbBackend, Step, Task, captured, failures, run};

const BUDGET: &str = "xtask/perf/budget.toml";

/// How many statements more a request may send on the large site than on the small one before it is
/// taken for one that asks once for each row. The small site shows three rows, the large one ten or
/// more.
const GROWTH: u64 = 3;

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Budget {
    /// First visits (`measure.mjs`).
    pages: BTreeMap<String, PageBudget>,
    /// Requests (`crates/corlith-admin/tests/bench.rs`), as `<request>, <visit>`.
    requests: BTreeMap<String, RequestBudget>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PageBudget {
    /// Everything the visit downloads, gzip.
    total_gzip_bytes: u64,
    /// Of it the scripts, gzip.
    script_gzip_bytes: u64,
    /// Of it the stylesheets, gzip.
    style_gzip_bytes: u64,
    /// Of it the HTML document, gzip; pages of the administration have an empty one.
    #[serde(default)]
    html_gzip_bytes: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RequestBudget {
    /// Statements sent to the database, on the large site.
    queries: u64,
    /// The answer, not compressed.
    bytes: u64,
    /// Why the statements may grow with the rows shown.
    #[serde(default)]
    per_row: Option<String>,
}

fn budget(root: &Path) -> Result<Budget, String> {
    let text = std::fs::read_to_string(root.join(BUDGET))
        .map_err(|error| format!("{BUDGET} cannot be read: {error}"))?;
    toml::from_str(&text).map_err(|error| format!("{BUDGET}: {error}"))
}

/// One number against its budget.
fn over(found: &mut Vec<String>, what: &str, name: &str, measured: Option<u64>, allowed: u64) {
    match measured {
        None => found.push(format!("{what}: {name} was not measured")),
        Some(measured) if measured > allowed => found.push(format!(
            "{what}: {name} grew to {measured} (budget {allowed}, {} more)",
            measured - allowed
        )),
        Some(_) => {}
    }
}

/// How the measured `pages` exceed the budget, one sentence each. What is measured and has no
/// budget, or has one and was not measured, is a problem too.
fn page_problems(report: &serde_json::Value, budget: &Budget) -> Vec<String> {
    let none = Vec::new();
    let pages = report["pages"].as_array().unwrap_or(&none);
    let mut found = Vec::new();
    for (name, allowed) in &budget.pages {
        let Some(page) = pages.iter().find(|page| page["page"] == name.as_str()) else {
            found.push(format!("{name}: not measured"));
            continue;
        };
        for (key, allowed) in [
            ("total_gzip_bytes", Some(allowed.total_gzip_bytes)),
            ("script_gzip_bytes", Some(allowed.script_gzip_bytes)),
            ("style_gzip_bytes", Some(allowed.style_gzip_bytes)),
            ("html_gzip_bytes", allowed.html_gzip_bytes),
        ] {
            if let Some(allowed) = allowed {
                over(&mut found, name, key, page[key].as_u64(), allowed);
            }
        }
    }
    for page in pages {
        let name = page["page"].as_str().unwrap_or("?");
        if !budget.pages.contains_key(name) {
            found.push(format!("{name}: has no budget"));
        }
    }
    found
}

/// As the budget calls a request of the report.
fn called(request: &serde_json::Value) -> String {
    let text = |key: &str| request[key].as_str().unwrap_or("?");
    format!("{}, {}", text("request"), text("visit"))
}

/// How the measured requests exceed the budget, one sentence each.
fn request_problems(report: &serde_json::Value, budget: &Budget) -> Vec<String> {
    let none = Vec::new();
    let requests = report["requests"].as_array().unwrap_or(&none);
    let mut found = Vec::new();
    for (name, allowed) in &budget.requests {
        let Some(request) = requests.iter().find(|request| called(request) == *name) else {
            found.push(format!("{name}: not measured"));
            continue;
        };
        let queries = request["queries"].as_u64();
        over(&mut found, name, "queries", queries, allowed.queries);
        over(
            &mut found,
            name,
            "bytes",
            request["bytes"].as_u64(),
            allowed.bytes,
        );
        let few = request["queries_few"].as_u64();
        if let (Some(few), Some(many), None) = (few, queries, &allowed.per_row)
            && many > few + GROWTH
        {
            found.push(format!(
                "{name}: sends {many} statements on the large site and {few} on the small one: \
                 one for each row?"
            ));
        }
    }
    for request in requests {
        let name = called(request);
        if !budget.requests.contains_key(&name) {
            found.push(format!("{name}: has no budget"));
        }
    }
    found
}

/// The report of the requests as a table.
fn table(report: &serde_json::Value) -> String {
    let none = Vec::new();
    let mut out = format!(
        "{:<38} {:>10} {:>10} {:>10} {:>9}\n",
        format!("on {}", report["database"].as_str().unwrap_or("?")),
        "statements",
        "small site",
        "bytes",
        "time, ms"
    );
    for request in report["requests"].as_array().unwrap_or(&none) {
        let number = |key: &str| request[key].as_u64().unwrap_or(0);
        let _ = writeln!(
            out,
            "{:<38} {:>10} {:>10} {:>10} {:>9.1}",
            called(request),
            number("queries"),
            number("queries_few"),
            number("bytes"),
            request["ms"].as_f64().unwrap_or(0.0)
        );
    }
    out
}

fn verdict(problems: &[String]) -> Result<(), String> {
    if problems.is_empty() {
        println!("xtask: everything is within its budget");
        return Ok(());
    }
    Err(format!(
        "over budget:\n{}\nMake it smaller again, or, where it is worth it, raise the number in \
         {BUDGET} in the same change and say why",
        problems.join("\n")
    ))
}

/// `cargo xtask perf`: build the frontend, measure, compare with the budget.
pub fn pages(root: &Path) -> Result<(), String> {
    for step in Task::Perf.steps() {
        run(root, &step)?;
    }
    let output = Command::new("node")
        .arg("xtask/perf/measure.mjs")
        .current_dir(root)
        .output()
        .map_err(|error| format!("could not run node: {error}"))?;
    if !output.status.success() {
        return Err(captured("measure.mjs failed", &output.stderr));
    }
    pages_result(
        &output.stdout,
        &budget(root)?,
        failures::on_github(),
        std::io::stdout(),
    )
}

/// Print the report `measure.mjs` made to `out`, standard output, and compare it with the budget.
fn pages_result(
    output: &[u8],
    budget: &Budget,
    github: bool,
    out: impl std::io::Write,
) -> Result<(), String> {
    let report: serde_json::Value = serde_json::from_slice(output)
        .map_err(|error| format!("measure.mjs printed no report: {error}"))?;
    failures::print_to(&String::from_utf8_lossy(output), github, out);
    verdict(&page_problems(&report, budget))
}

/// The measurement's report, from the root and from the crate the test runs in.
const REPORT: &str = "target/bench.json";

/// Measure the requests on the database `$url` names. Every feature, as `test-db` has them, so that
/// nothing is compiled a second time where that ran before.
macro_rules! measurement {
    ($url:expr) => {
        Step {
            dir: ".",
            program: "cargo",
            args: &[
                "test",
                "--package",
                "corlith-admin",
                "--all-features",
                "--test",
                "bench",
                "--",
                "--ignored",
            ],
            env: &[
                ("TEST_DATABASE_URL", $url),
                ("CORLITH_BENCH_REPORT", "../../target/bench.json"),
            ],
        }
    };
}

/// The steps before the comparison: the database's service, where there is one, and the measurement.
pub fn steps(database: DbBackend) -> Vec<Step> {
    match database {
        DbBackend::Sqlite => vec![measurement!(crate::SQLITE_URL)],
        DbBackend::Postgres => vec![crate::UP, measurement!(crate::POSTGRES_URL)],
        DbBackend::Mysql => vec![crate::UP_MYSQL, measurement!(crate::MYSQL_URL)],
        DbBackend::Mariadb => vec![crate::UP_MARIADB, measurement!(crate::MARIADB_URL)],
    }
}

/// `cargo xtask bench`: measure every kind of request, compare with the budget.
pub fn requests(root: &Path, database: DbBackend) -> Result<(), String> {
    let report = root.join(REPORT);
    let folder = root.join("target");
    std::fs::create_dir_all(&folder)
        .map_err(|error| format!("{} cannot be made: {error}", folder.display()))?;
    // An earlier run's report is not this one's.
    let _ = std::fs::remove_file(&report);
    for step in steps(database) {
        run(root, &step)?;
    }
    let text = std::fs::read(&report).map_err(|error| format!("{REPORT}: {error}"))?;
    let report: serde_json::Value =
        serde_json::from_slice(&text).map_err(|error| format!("{REPORT} is no report: {error}"))?;
    failures::print_to(&table(&report), failures::on_github(), std::io::stdout());
    verdict(&request_problems(&report, &budget(root)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const BUDGET: &str = r#"
[pages.home]
total_gzip_bytes = 100
script_gzip_bytes = 60
style_gzip_bytes = 20
html_gzip_bytes = 10

[requests]
"item, cold" = { queries = 12, bytes = 500 }
"items, token" = { queries = 40, bytes = 500, per_row = "one per author" }
"#;

    fn budget() -> Budget {
        toml::from_str(BUDGET).expect("a budget")
    }

    /// Fifty-fifth review AV8: the report goes to standard output, as it is where nobody obeys
    /// commands in it and fenced where the runner would.
    #[test]
    fn the_perf_report_is_printed_to_standard_output() {
        let report = "{ \"pages\": [] }";
        let printed = |github: bool| {
            let mut out = Vec::new();
            pages_result(report.as_bytes(), &budget(), github, &mut out)
                .expect_err("no page was measured");
            String::from_utf8(out).expect("text")
        };
        assert_eq!(printed(false), format!("{report}\n"));
        let fenced = printed(true);
        assert!(fenced.starts_with("::stop-commands::"), "{fenced}");
        assert!(fenced.contains(&format!("\n{report}\n::")), "{fenced}");
    }

    #[test]
    fn a_page_over_its_budget_or_not_measured_is_named() {
        let page = |total: u64| {
            json!({ "pages": [{
                "page": "home", "total_gzip_bytes": total, "script_gzip_bytes": 60,
                "style_gzip_bytes": 20, "html_gzip_bytes": 10, "ssr_ms_p95": 9_000.0,
            }]})
        };
        // However long it took.
        assert_eq!(page_problems(&page(100), &budget()), Vec::<String>::new());
        assert_eq!(
            page_problems(&page(130), &budget()),
            ["home: total_gzip_bytes grew to 130 (budget 100, 30 more)"]
        );
        assert_eq!(page_problems(&json!({}), &budget()), ["home: not measured"]);
        let half =
            json!({ "pages": [{ "page": "home", "total_gzip_bytes": 1 }, { "page": "new" }]});
        let problems = page_problems(&half, &budget());
        assert_eq!(
            problems,
            [
                "home: script_gzip_bytes was not measured",
                "home: style_gzip_bytes was not measured",
                "home: html_gzip_bytes was not measured",
                "new: has no budget",
            ]
        );
    }

    #[test]
    fn a_request_over_its_budget_or_one_statement_per_row_is_named() {
        let measured = |queries: u64, few: u64, bytes: u64| {
            json!({ "requests": [
                { "request": "item", "visit": "cold", "queries": queries, "queries_few": few,
                  "bytes": bytes, "ms": 9_000.0 },
                { "request": "items", "visit": "token", "queries": 40, "queries_few": 4,
                  "bytes": 1, "ms": 1.0 },
            ]})
        };
        let problems =
            |queries, few, bytes| request_problems(&measured(queries, few, bytes), &budget());
        assert_eq!(problems(12, 9, 500), Vec::<String>::new());
        assert_eq!(
            problems(13, 12, 501),
            [
                "item, cold: queries grew to 13 (budget 12, 1 more)",
                "item, cold: bytes grew to 501 (budget 500, 1 more)",
            ]
        );
        assert_eq!(
            problems(12, 8, 1),
            [
                "item, cold: sends 12 statements on the large site and 8 on the small one: one for each row?"
            ]
        );
        let other = json!({ "requests": [{ "request": "x", "visit": "cold" }]});
        assert_eq!(
            request_problems(&other, &budget()),
            [
                "item, cold: not measured",
                "items, token: not measured",
                "x, cold: has no budget",
            ]
        );
    }

    /// The file in the repository is one, and its exceptions say why.
    #[test]
    fn the_budget_can_be_read() {
        let budget = super::budget(&crate::repo_root()).expect("the budget");
        assert!(!budget.pages.is_empty() && !budget.requests.is_empty());
        for (name, request) in &budget.requests {
            let why = request.per_row.as_deref();
            assert!(why.is_none_or(|why| why.len() > 20), "{name}: say why");
        }
        assert_eq!(
            Task::Perf.steps(),
            vec![crate::FRONTEND_BUILD, crate::BUILT_FRONTEND]
        );
    }
}
