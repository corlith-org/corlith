//! The server's compiler and the canvas's (`frontend/src/design/compile`) make the same bytes of
//! designs neither was written for: random ones made from the table, some with values it does
//! not allow, which both must refuse. Needs Node 24, as the frontend does.
//!
//! A failure names its seed; `CORLITH_DESIGN_SEED=<seed>` runs that one again.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use corlith_design::{Device, Table, compile};
use serde_json::{Value, json};

#[path = "common/random.rs"]
mod random;

use random::Maker;

const DESIGNS: usize = 2_000;

fn by_node(cases: &Value) -> Vec<Value> {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/compile.mjs");
    let mut node = Command::new("node")
        .arg(script)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("Node 24 or newer runs (the frontend needs it too)");
    let input = serde_json::to_vec(cases).expect("json");
    let mut stdin = node.stdin.take().expect("standard input");
    // The script reads everything before it answers, so this cannot wait on a full pipe.
    stdin.write_all(&input).expect("the script reads");
    drop(stdin);
    let output = node.wait_with_output().expect("the script ends");
    assert!(output.status.success(), "the canvas's compiler failed");
    serde_json::from_slice(&output.stdout).expect("json")
}

#[test]
fn both_compilers_make_the_same_bytes_of_random_designs() {
    let seed = random::seed();
    let cases = Maker::new(seed).cases(DESIGNS);
    let theirs = by_node(&Value::Array(cases.clone()));
    assert_eq!(theirs.len(), cases.len());
    let (mut compiled, mut refused) = (0, 0);
    for (case, theirs) in cases.iter().zip(&theirs) {
        let devices: Vec<Device> =
            serde_json::from_value(case["devices"].clone()).expect("devices");
        let ours = match compile(Table::core(), &case["design"], &devices) {
            Ok(out) => {
                compiled += 1;
                assert!(
                    !out.css.contains("url(") && !out.css.contains("@import"),
                    "seed {seed}: nothing is loaded by a sheet: {case}"
                );
                json!({ "css": out.css, "fingerprint": out.fingerprint, "page": out.page, "classes": out.classes })
            }
            Err(_) => {
                refused += 1;
                json!({ "refused": true })
            }
        };
        assert_eq!(&ours, theirs, "seed {seed}: {case}");
    }
    assert!(
        compiled > DESIGNS / 2 && refused > DESIGNS / 50,
        "seed {seed}: {compiled} compiled, {refused} refused: the comparison says little"
    );
}
