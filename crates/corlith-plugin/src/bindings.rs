//! Host-side bindings: one `bindgen!` world per supported interface version.
//!
//! * [`current`] is generated from `wit/plugin.wit` (the interface new plugins target).
//! * [`v0_1`] is generated from `wit/frozen/plugin@0.1.0.wit`, a byte-for-byte frozen copy
//!   of the previous release (its hash is pinned by a test so it can never be edited).
//!
//! Both worlds are linked into the same [`Linker`](wasmtime::component::Linker): their
//! imports have different versioned names (`corlith:plugin/host@0.1.0` and `@0.2.0`), and
//! the previous version's host imports delegate to the current ones through
//! [`crate::compat`], so the capability broker stays the single gate.
#![allow(missing_debug_implementations, clippy::all)]

/// The current interface, `corlith:plugin@0.2.0`.
pub(crate) mod current {
    wasmtime::component::bindgen!({
        path: "../../wit/plugin.wit",
        world: "plugin",
        imports: { default: async | trappable },
        exports: { default: async },
    });
}

/// The previous interface, `corlith:plugin@0.1.0` (deprecated, still supported).
pub(crate) mod v0_1 {
    wasmtime::component::bindgen!({
        path: "../../wit/frozen/plugin@0.1.0.wit",
        world: "plugin",
        imports: { default: async | trappable },
        exports: { default: async },
    });
}

pub(crate) use current::corlith;
