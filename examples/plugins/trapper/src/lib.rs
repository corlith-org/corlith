//! A plugin that instantiates but traps on every call: what a broken release looks like
//! to the host. Used by the host's tests (start probe before swap).

use corlith_plugin_sdk::prelude::*;

#[derive(Default)]
struct Trapper;

impl Plugin for Trapper {
    fn on_hook(&self, hook: &str, _payload: Value) -> Result<Value> {
        panic!("trapper fixture traps on every hook ({hook})")
    }

    fn on_request(&self, request: Request) -> Result<Response> {
        panic!("trapper fixture traps on every request ({})", request.path)
    }
}

register_plugin!(Trapper);
