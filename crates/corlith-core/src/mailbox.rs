//! Which addresses are one mailbox.

/// The mailbox that `address`, folded already, delivers to, as one key for limits and suppression:
/// without a `+tag` sub-address (RFC 5233) and with the domain in its ASCII (IDNA) form. So
/// `victim+promo@example.com` counts as `victim@example.com`. Never a key for whose address it is:
/// not every mail server treats a tag so.
pub fn mailbox_key(address: &str) -> String {
    let (local, domain) = address.rsplit_once('@').unwrap_or((address, ""));
    let local = local.split_once('+').map_or(local, |(base, _)| base);
    let domain = idna::domain_to_ascii(domain).unwrap_or_else(|_| domain.to_owned());
    format!("{local}@{domain}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_and_spellings_of_the_domain_are_one_mailbox() {
        assert_eq!(mailbox_key("ann+a+b@example.com"), "ann@example.com");
        assert_eq!(
            mailbox_key("ann@exämple.org"),
            mailbox_key("ann@xn--exmple-cua.org")
        );
        assert_ne!(
            mailbox_key("ann.lee@example.com"),
            mailbox_key("annlee@example.com")
        );
    }
}
