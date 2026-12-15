//! The single place the product name lives. Renaming the product starts here.

/// Human-readable product name.
pub const NAME: &str = "Corlith";
/// Lowercase identifier used for file names, cookie prefixes and the like.
pub const SLUG: &str = "corlith";
/// Prefix for environment variables, e.g. `CORLITH_DATABASE__URL`.
pub const ENV_PREFIX: &str = "CORLITH_";
/// Default settings file looked up in the working directory.
pub const SETTINGS_FILE: &str = "corlith.toml";
