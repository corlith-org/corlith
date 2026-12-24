//! `robots.txt`: the operator's text (checked) and a safe default.

use corlith_core::{Message, Text, msg};

/// Largest accepted `robots.txt`, in bytes.
pub const MAX_ROBOTS_BYTES: usize = 8 * 1024;

/// The default: crawlers may read the public site but not the administration or the
/// account pages.
pub const DEFAULT: &str = "User-agent: *\nDisallow: /admin\nDisallow: /login\nDisallow: /register\nDisallow: /verify\nDisallow: /forgot-password\nDisallow: /reset-password\nDisallow: /sign-in-link\n";

/// Why a `robots.txt` was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RobotsError {
    TooLong,
    Characters,
}

impl RobotsError {
    /// What is wrong, as a message.
    pub fn message(&self) -> Message {
        match self {
            Self::TooLong => msg!("paths-robots-too-long", max = MAX_ROBOTS_BYTES),
            Self::Characters => msg!("paths-robots-characters"),
        }
    }
}

impl std::fmt::Display for RobotsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", Text::from(self.message()))
    }
}

impl std::error::Error for RobotsError {}

/// `text` checked (printable text, tabs and line breaks; at most [`MAX_ROBOTS_BYTES`]), with
/// `\r\n` made `\n` and a final line break.
pub fn check(text: &str) -> Result<String, RobotsError> {
    let text = text.replace("\r\n", "\n");
    if text.len() > MAX_ROBOTS_BYTES {
        return Err(RobotsError::TooLong);
    }
    if text
        .chars()
        .any(|c| (c.is_control() && c != '\n' && c != '\t') || crate::canonical::is_invisible(c))
    {
        return Err(RobotsError::Characters);
    }
    let mut text = text.trim_end().to_owned();
    text.push('\n');
    Ok(text)
}

/// What `/robots.txt` serves: the checked `text` and, when the sitemap is on, a `Sitemap:`
/// line naming it (`sitemap` is its absolute URL).
pub fn render(text: &str, sitemap: Option<&str>) -> String {
    let mut out = text.to_owned();
    if !out.ends_with('\n') {
        out.push('\n');
    }
    if let Some(url) = sitemap {
        out.push_str("\nSitemap: ");
        out.push_str(url);
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn robots_text() {
        assert_eq!(
            check("User-agent: *\r\nDisallow:\r\n\r\n"),
            Ok("User-agent: *\nDisallow:\n".into())
        );
        assert_eq!(check("a\u{0}b"), Err(RobotsError::Characters));
        assert_eq!(check("a\rb"), Err(RobotsError::Characters));
        assert_eq!(check(&"x".repeat(9000)), Err(RobotsError::TooLong));
        assert!(check(DEFAULT).is_ok());
        // Every page that takes a sign-in, a sign-up or a link of a message or of the operator.
        for page in [
            "/admin",
            "/login",
            "/register",
            "/verify",
            "/forgot-password",
            "/reset-password",
            "/sign-in-link",
        ] {
            assert!(DEFAULT.contains(&format!("\nDisallow: {page}\n")), "{page}");
        }
        let served = render(DEFAULT, Some("https://example.org/sitemap.xml"));
        assert!(served.ends_with("\nSitemap: https://example.org/sitemap.xml\n"));
        assert_eq!(render("x", None), "x\n");
    }
}
