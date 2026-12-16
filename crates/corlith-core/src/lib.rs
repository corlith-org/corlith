//! Framework primitives shared by every other crate.
//!
//! This crate has no knowledge of HTTP, SQL or WebAssembly. It defines the vocabulary the
//! rest of the system speaks: [`Error`], [`Settings`], [`MachineName`], the [`HookBus`]
//! extension mechanism, the [`PermissionRegistry`] and [`ValidationErrors`].

pub mod brand;
mod error;
pub mod hooks;
mod machine_name;
pub mod permission;
pub mod settings;
mod validation;

pub use error::{Error, Result};
pub use hooks::{HookBus, HookHandler, handler_fn};
pub use machine_name::MachineName;
pub use permission::{Permission, PermissionRegistry};
pub use settings::{Environment, Settings};
pub use validation::ValidationErrors;

/// User-facing text: messages of the interface catalogue and plain text (see `corlith-i18n`).
pub use corlith_i18n::{Arg, Message, Text, msg};
