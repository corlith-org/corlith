//! Themes (see `docs/ARCHITECTURE.md`, "Themes, zones and placements").
//!
//! A **theme** is a package of kind `theme`: signed, installed, reviewed, staged, activated
//! and rolled back exactly like a plugin package (`corlith-plugin`), but it carries no
//! code. It is data a theme author may write without being trusted:
//!
//! * [`spec::ThemeSpec`], the manifest's `[theme]` section: stylesheets, the zones its pages
//!   have and the arrangement of each kind of page (from the fixed [`vocabulary`]), font
//!   files, the defaults of the design tokens and the theme's own options;
//! * stylesheets, which never reach a browser as written: [`css::filter`] parses them,
//!   checks every part against allow-lists and writes them out again inside the theme's
//!   scope, with every `url()` pointing at the theme's own fingerprinted files;
//! * images, SVG images and fonts, checked by their contents ([`compile::ContentCheck`]).
//!
//! Corlith's own React components render every public page; a theme decides how they look
//! and which zones they show, never what runs. [`settings::ThemeSettings`] are a site's
//! typed choices (colours held to WCAG AA contrast, fonts from a list, options, a logo from
//! the media library).
//!
//! Pure: no I/O. The kernel's `themes` module compiles, stores and serves them.

pub mod compile;
pub mod css;
pub mod placements;
pub mod settings;
pub mod spec;
pub mod vocabulary;

pub use crate::compile::{ASSETS_MOUNT, CompiledTheme, ContentCheck, ThemeFile, asset_url};
pub use crate::placements::{Conditions, PageContext, PieceSpec, Placement, Placements};
pub use crate::settings::{SETTINGS_PREFIX, ThemeSettings, contrast};
pub use crate::spec::{ThemeSpec, Tokens};
pub use crate::vocabulary::{Arrangement, PageKind, Zone};
