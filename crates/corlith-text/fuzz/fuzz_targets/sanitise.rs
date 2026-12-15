//! The bare sanitiser of every built-in policy: never panics; a failure is an input error;
//! sanitising is idempotent and its output is no larger than the output budget.
#![no_main]

use corlith_text::{Limits, Policy, Sanitiser};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let input = String::from_utf8_lossy(data);
    for policy in [Policy::plain(), Policy::basic(), Policy::rich()] {
        let sanitiser = Sanitiser::new(policy, Limits::default()).expect("valid");
        match sanitiser.sanitise(&input) {
            Ok(once) => {
                assert!(once.len() <= Limits::default().max_output_bytes);
                assert_eq!(sanitiser.sanitise(once.as_str()).expect("again"), once);
            }
            Err(error) => assert!(error.is_input_error(), "{error}"),
        }
    }
});
