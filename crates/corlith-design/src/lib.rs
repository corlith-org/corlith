//! The Page Designer's styles (docs/design/page-designer.md, section 4).
//!
//! A design holds typed values, never CSS. `properties.json` is the one place a property is
//! defined: its value type and bounds, the CSS it becomes, the areas that take it, whether it
//! may differ by device or state. [`Table`] reads it and [`compile`] turns a design into the
//! page's stylesheet and the class names of its parts.
//!
//! [`compile_page`] is what the server calls: the same within the table's limits, with the sheet
//! checked before anyone gets it.
//!
//! The editor's canvas draws with a second compiler, `frontend/src/design/compile`, which
//! reads the same table. Both must give the same bytes: `samples/` holds the golden cases each
//! is tested against, and `tests/typescript.rs` sends random designs through both.

mod compile;
mod page;
mod table;

pub use compile::{Compiled, Widths, compile, compile_shared, widths};
pub use page::{Fault, SheetCheck, compile_page, count_values, permissions, source_key};
pub use table::{Device, Property, Refusal, Table};
