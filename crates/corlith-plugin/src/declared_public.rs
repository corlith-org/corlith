//! What a manifest declares about public pages: pages of a visitor's own area, what the site's
//! script counts, where missing pages lead and whose guest ids it shares.

use std::collections::BTreeSet;

use corlith_core::{Text, ValidationErrors, msg};
use serde::{Deserialize, Serialize};

use crate::capability::Capability;
use crate::declared::{count, refuse};
use crate::manifest::{Manifest, Method, text};
use crate::packages::Callers;

/// One `[[account_pages]]` entry: a page under the account address of the site, for the person
/// signed in only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccountPage {
    pub title: String,
    /// The path of a public `GET` route with `signed_in = true` and no placeholders.
    pub route: String,
}

impl Manifest {
    pub(crate) fn validate_public(&self, errors: &mut ValidationErrors) {
        let mut seen = BTreeSet::new();
        for page in &self.account_pages {
            text(errors, "account_pages", &page.title, 200, true);
            let served = self.routes.iter().any(|route| {
                route.path == page.route && route.method == Method::Get && route.signed_in
            });
            if !served || page.route.contains('{') || !seen.insert(page.route.as_str()) {
                let why = "names one `GET` route with `signed_in = true`, without placeholders";
                refuse(errors, "account_pages", &page.title, why);
            }
        }
        count(errors, "account_pages", self.account_pages.len());

        self.needs(
            errors,
            "measures",
            !self.measures.is_empty(),
            &Capability::VisitsRead,
        );
        let mut seen = BTreeSet::new();
        for measure in &self.measures {
            let name = measure.name.as_str();
            if let Some(why) = measure.problem() {
                refuse(errors, "measures", name, why);
            }
            if !seen.insert(name) {
                errors.add("measures", msg!("plugin-declared-twice", name = name));
            }
        }
        count(errors, "measures", self.measures.len());

        self.needs(
            errors,
            "redirect_rules",
            !self.redirect_rules.is_empty(),
            &Capability::RedirectsRules,
        );
        for rule in &self.redirect_rules {
            if let Err(error) = rule.check() {
                refuse(errors, "redirect_rules", &rule.pattern, &error.message);
            }
        }
        count(errors, "redirect_rules", self.redirect_rules.len());

        if let Some(path) = &self.main_page
            && self.main_page().is_none()
        {
            let why = "not a GET page of the administration without placeholders";
            refuse(errors, "main_page", path, why);
        }
        let guests = self.guest_scope.is_some() || self.guest_moved.is_some();
        self.needs(errors, "guest_scope", guests, &Capability::VisitorGuest);
        if let Some(id) = &self.guest_scope
            && (*id == self.id || self.dependency(id).is_none())
        {
            refuse(errors, "guest_scope", id.as_str(), "not a dependency");
        }
        if let Some(name) = &self.guest_moved {
            // Another package that could call it would take over anybody's guest data.
            let own = self.action(name).is_some_and(
                |action| matches!(&action.callers, Callers::These(callers) if callers.is_empty()),
            );
            if !own {
                let why = "not one of `[[actions]]` without `callers`";
                refuse(errors, "guest_moved", name, why);
            }
        }
    }

    pub(crate) fn public_declarations(&self, out: &mut Vec<Text>) {
        for page in &self.account_pages {
            out.push(msg!("plugin-declares-account-page", title = page.title.as_str()).into());
        }
        for measure in &self.measures {
            out.push(
                msg!(
                    "plugin-declares-measure",
                    name = measure.name.as_str(),
                    what = serde_json::to_value(measure.what)
                        .ok()
                        .and_then(|what| what.as_str().map(str::to_owned))
                        .unwrap_or_default(),
                    pattern = measure.pattern.as_deref().unwrap_or_default()
                )
                .into(),
            );
        }
        for rule in &self.redirect_rules {
            out.push(
                msg!(
                    "plugin-declares-redirect",
                    pattern = rule.pattern.as_str(),
                    target = rule.target.as_str(),
                    status = rule.status
                )
                .into(),
            );
        }
        if let Some(id) = &self.guest_scope {
            out.push(msg!("plugin-declares-guest-scope", package = id.as_str()).into());
        }
    }

    pub(crate) fn public_since(&self, old: &Self, changes: &mut Vec<String>) {
        for page in &self.account_pages {
            if !old.account_pages.contains(page) {
                changes.push(format!("account page `{}`", page.route));
            }
        }
        for measure in &self.measures {
            if !old.measures.contains(measure) {
                changes.push(format!("measure `{}`", measure.name));
            }
        }
        for rule in &self.redirect_rules {
            if !old.redirect_rules.contains(rule) {
                changes.push(format!("redirect `{}`", rule.pattern));
            }
        }
        if self.guest_scope.is_some() && self.guest_scope != old.guest_scope {
            changes.push("guest scope".to_owned());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = r#"
        id = "shop"
        name = "Shop"
        version = "1.0.0"
        api_version = "0.3"
        capabilities = ["visits:read", "redirects:rules", "visitor:guest"]
        guest_scope = "cart"
        guest_moved = "take_over"

        [dependencies]
        cart = "^1.0"

        [[actions]]
        name = "take_over"
        input = { guest = "text", account = "text" }

        [[routes]]
        method = "GET"
        path = "orders"
        audience = "public"
        signed_in = true

        [[routes]]
        method = "POST"
        path = "order"
        audience = "public"
        challenge = true

        [[account_pages]]
        title = "My orders"
        route = "orders"

        [[measures]]
        name = "partner"
        what = "clicks"
        pattern = "partner.example"

        [[redirect_rules]]
        pattern = "/products/"
        kind = "starts_with"
        target = "/shop"
    "#;

    #[test]
    fn what_public_pages_need_is_checked_shown_and_reviewed_again() {
        let parse = |toml: &str| Manifest::parse(toml.as_bytes());
        let manifest = parse(BASE).expect("valid");
        let said: Vec<String> = manifest
            .declarations()
            .iter()
            .map(ToString::to_string)
            .collect();
        for needle in ["My orders", "partner.example", "/products/", "cart"] {
            assert!(
                said.iter().any(|line| line.contains(needle)),
                "{needle} not in {said:?}"
            );
        }
        for (from, to, why) in [
            ("\n        signed_in = true", "", "signed_in"),
            ("route = \"orders\"", "route = \"order\"", "signed_in"),
            (
                "path = \"order\"\n        audience = \"public\"",
                "path = \"order\"\n        permission = \"content.view\"",
                "order",
            ),
            ("pattern = \"partner.example\"", "", "pattern"),
            (
                "target = \"/shop\"",
                "target = \"https://evil.example/\"",
                "target",
            ),
            ("target = \"/shop\"", "target = \"/admin\"", "core"),
            ("\"redirects:rules\", ", "", "redirects:rules"),
            ("\"visits:read\", ", "", "visits:read"),
            (", \"visitor:guest\"", "", "visitor:guest"),
            (
                "guest_scope = \"cart\"",
                "guest_scope = \"other\"",
                "dependency",
            ),
            (
                "guest_scope = \"cart\"",
                "guest_scope = \"shop\"",
                "dependency",
            ),
            (
                "name = \"take_over\"",
                "name = \"take_over\"\n        callers = \"any\"",
                "callers",
            ),
            (
                "guest_moved = \"take_over\"",
                "guest_moved = \"other\"",
                "callers",
            ),
        ] {
            assert!(BASE.contains(from), "{from}");
            let error = parse(&BASE.replacen(from, to, 1))
                .expect_err(to)
                .to_string();
            assert!(error.contains(why), "{error:?} lacks {why:?}");
        }
        assert!(manifest.declared_since(&manifest).is_empty());
        let mut old = manifest.clone();
        old.account_pages.clear();
        old.measures.clear();
        old.redirect_rules.clear();
        old.guest_scope = None;
        assert_eq!(manifest.declared_since(&old).len(), 4);
    }
}
