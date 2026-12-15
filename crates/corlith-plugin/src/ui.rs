//! Declarative UI documents returned by plugin routes.
//!
//! The format is defined once, in the guest SDK (`sdk/corlith-plugin-sdk/src/ui.rs`), and
//! compiled into this crate verbatim so host validation and guest construction can never
//! drift apart.

#[path = "../../../sdk/corlith-plugin-sdk/src/ui.rs"]
mod shared;

use corlith_core::{Error, ValidationErrors};

pub use self::shared::*;

/// Parse and validate a UI document for the plugin mounted at `mount`, as a framework
/// validation error listing every problem.
pub fn parse_document(bytes: &[u8], mount: &str) -> Result<UiDocument, Error> {
    UiDocument::parse(bytes, mount).map_err(|problems| {
        let mut errors = ValidationErrors::new();
        for problem in problems {
            let field = if problem.path.is_empty() {
                "ui".to_owned()
            } else {
                format!("ui.{}", problem.path)
            };
            errors.add(field, problem.message);
        }
        Error::Validation(errors)
    })
}
