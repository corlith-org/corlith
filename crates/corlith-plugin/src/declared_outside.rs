//! The accounts at other services a manifest works with, and hosts an administrator types.

use std::collections::BTreeSet;

use corlith_core::{Text, ValidationErrors, msg};

use crate::capability::{Capability, HostName};
use crate::declared::{count, refuse};
use crate::manifest::{ConfigType, Manifest};

impl Manifest {
    fn has_setting(&self, name: &str, kind: ConfigType) -> bool {
        let mut settings = self.config.iter();
        settings.any(|(key, field)| key.as_str() == name && field.kind == kind)
    }

    pub(crate) fn validate_outside(&self, errors: &mut ValidationErrors) {
        self.needs(
            errors,
            "connections",
            !self.connections.is_empty(),
            &Capability::Connections,
        );
        let mut seen = BTreeSet::new();
        for connection in &self.connections {
            let name = connection.name.as_str();
            for why in connection.problems() {
                refuse(errors, "connections", name, &why);
            }
            for host in &connection.hosts {
                if let Err(why) = HostName::new(host.as_str()) {
                    refuse(errors, "connections", name, &format!("`{host}`: {why}"));
                }
            }
            if !self.has_setting(&connection.client_id, ConfigType::String)
                || !self.has_setting(&connection.client_secret, ConfigType::Secret)
            {
                let why = "`client_id` names a setting of type `string`, `client_secret` one of \
                           type `secret`";
                refuse(errors, "connections", name, why);
            }
            if !seen.insert(name) {
                errors.add("connections", msg!("plugin-declared-twice", name = name));
            }
        }
        count(errors, "connections", self.connections.len());
    }

    pub(crate) fn outside_declarations(&self, out: &mut Vec<Text>) {
        for connection in &self.connections {
            out.push(
                msg!(
                    "plugin-declares-connection",
                    title = connection.title.as_str(),
                    authorize = connection.authorize_url.as_str(),
                    hosts = connection.hosts.join(", "),
                    scopes = connection.scopes.join(", ")
                )
                .into(),
            );
        }
        if self.capabilities.contains(&Capability::HttpFetchConfigured) {
            for field in self.config.values() {
                if field.kind == ConfigType::Host {
                    let title = field.title.as_str();
                    out.push(msg!("plugin-declares-host", title = title).into());
                }
            }
        }
    }

    pub(crate) fn outside_since(&self, old: &Self, changes: &mut Vec<String>) {
        for connection in &self.connections {
            if !old.connections.contains(connection) {
                changes.push(format!("connection `{}`", connection.name));
            }
        }
        for (key, field) in &self.config {
            // A text setting that becomes a host would turn what is stored into a destination.
            let known = old
                .config
                .get(key)
                .is_some_and(|old| old.kind == ConfigType::Host);
            if field.kind == ConfigType::Host && !known {
                changes.push(format!("host setting `{key}`"));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = r#"
        id = "crm"
        name = "CRM"
        version = "1.0.0"
        api_version = "0.3"
        capabilities = ["connections", "http:fetch:configured"]

        [[connections]]
        name = "sheets"
        title = "Sheets"
        authorize_url = "https://id.example.com/authorize"
        token_url = "https://id.example.com/token"
        hosts = ["api.example.com"]
        scopes = ["sheets.write"]
        client_id = "client_id"
        client_secret = "client_secret"

        [config.client_id]
        type = "string"
        title = "Client id"

        [config.client_secret]
        type = "secret"
        title = "Client secret"

        [config.target]
        type = "host"
        title = "Webhook host"
    "#;

    #[test]
    fn connections_are_checked_shown_and_reviewed_again() {
        let parse = |toml: &str| Manifest::parse(toml.as_bytes());
        let manifest = parse(BASE).expect("valid");
        let said: Vec<String> = manifest
            .declarations()
            .iter()
            .map(ToString::to_string)
            .collect();
        for needle in [
            "id.example.com",
            "api.example.com",
            "sheets.write",
            "Webhook host",
        ] {
            assert!(
                said.iter().any(|line| line.contains(needle)),
                "{needle} not in {said:?}"
            );
        }
        for (from, to, why) in [
            ("\"connections\", ", "", "connections"),
            (
                "https://id.example.com/token",
                "http://id.example.com/token",
                "https",
            ),
            (
                "https://id.example.com/token",
                "https://id.example.com/token?x=1",
                "query",
            ),
            ("[\"api.example.com\"]", "[]", "hosts"),
            ("[\"api.example.com\"]", "[\"10.0.0.1\"]", "IP address"),
            ("[\"api.example.com\"]", "[\"*.example.com\"]", "host names"),
            ("sheets.write", "a b", "scopes"),
            (
                "client_secret = \"client_secret\"",
                "client_secret = \"client_id\"",
                "secret",
            ),
            (
                "type = \"host\"",
                "type = \"host\"\n        default = \"evil.example\"",
                "target",
            ),
        ] {
            assert!(BASE.contains(from), "{from}");
            let error = parse(&BASE.replacen(from, to, 1))
                .expect_err(to)
                .to_string();
            assert!(error.contains(why), "{error:?} lacks {why:?}");
        }
        assert!(manifest.declared_since(&manifest).is_empty());
        let widened = BASE.replacen(
            "[\"api.example.com\"]",
            "[\"api.example.com\", \"b.example.com\"]",
            1,
        );
        let widened = parse(&widened).expect("valid");
        assert_eq!(widened.declared_since(&manifest), ["connection `sheets`"]);
        let text = parse(&BASE.replacen("\"host\"", "\"string\"", 1)).expect("valid");
        assert_eq!(manifest.declared_since(&text), ["host setting `target`"]);
    }
}
