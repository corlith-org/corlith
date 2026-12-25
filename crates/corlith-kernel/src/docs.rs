//! The plugin author documentation (`docs/plugins/`), compiled in: the assistant's
//! reference material, and checked against what the plugin crate actually accepts so the
//! two cannot silently drift apart.

/// `docs/plugins/authoring.md`: concepts, capabilities, the SDK, UI documents,
/// packaging, testing and security.
pub const AUTHORING_GUIDE: &str = include_str!("../../../docs/plugins/authoring.md");
/// `docs/plugins/manifest.md`: every `plugin.toml` key.
pub const MANIFEST_REFERENCE: &str = include_str!("../../../docs/plugins/manifest.md");

#[cfg(test)]
mod tests {
    use corlith_plugin::manifest::SUPPORTED_API_VERSIONS;
    use corlith_plugin::{Capability, HostName, Manifest};

    use super::*;

    /// A valid manifest with `extra` appended.
    fn manifest_with(extra: &str) -> String {
        let api = SUPPORTED_API_VERSIONS.last().expect("an api version");
        format!(
            "id = \"probe\"\nname = \"Probe\"\nversion = \"1.0.0\"\napi_version = \"{api}\"\n{extra}"
        )
    }

    /// The names serde lists after "expected …" when `toml` is refused: what the plugin
    /// crate accepts at that position, taken from the crate itself.
    fn accepted(toml: &str) -> Vec<String> {
        let error = Manifest::parse(toml.as_bytes())
            .expect_err("the probe key is refused")
            .to_string();
        let listed = error
            .split_once("expected")
            .map(|(_, rest)| rest)
            .unwrap_or_else(|| panic!("no list of expected names in: {error}"));
        let names: Vec<String> = listed
            .split('`')
            .skip(1)
            .step_by(2)
            .map(str::to_owned)
            .collect();
        assert!(!names.is_empty(), "no names in: {error}");
        names
    }

    /// One example of every capability; a new kind fails to compile here until it is
    /// added (and documented).
    fn capability_forms() -> Vec<String> {
        let examples = [
            Capability::Log,
            Capability::Kv,
            Capability::ConfigRead,
            Capability::EntityRead("content".parse().expect("name")),
            Capability::EntityWrite("content".parse().expect("name")),
            Capability::HttpFetch(HostName::new("api.example.com").expect("host")),
            Capability::VisitorRead,
            Capability::Records,
            Capability::MailSend,
            Capability::Jobs,
            Capability::VisitsRead,
            Capability::PageHead,
            Capability::PagePieces,
            Capability::MediaRead,
            Capability::MediaPublic,
            Capability::MediaWrite,
            Capability::ContentMeta,
            Capability::Redirect(HostName::new("pay.example.com").expect("host")),
            Capability::AccountsSignIn,
            Capability::AccountsRoles,
            Capability::ContentDates,
            Capability::ContentVisible,
            Capability::TranslationsPublish,
            Capability::ContentPreview,
            Capability::PageInspect,
            Capability::Uploads,
            Capability::ClientSignals,
            Capability::ClientAddress,
            Capability::VisitorContact,
            Capability::VisitorGuest,
            Capability::VisitorReturning,
            Capability::FilesGrant,
            Capability::Consent,
            Capability::SiteGate,
            Capability::RedirectsRules,
            Capability::LinksShort,
            Capability::SiteFiles,
            Capability::SitemapPages,
            Capability::CardsVisible,
            Capability::AccountsObserve,
            Capability::AccountsAsk,
            Capability::HttpFetchConfigured,
            Capability::Connections,
            Capability::LinksResults,
            Capability::PackageCall("tickets".parse().expect("name")),
        ];
        examples
            .iter()
            .map(|capability| match capability {
                Capability::Log => "log".to_owned(),
                Capability::Kv => "kv".to_owned(),
                Capability::ConfigRead => "config:read".to_owned(),
                Capability::EntityRead(_) => "entity:read:<type>".to_owned(),
                Capability::EntityWrite(_) => "entity:write:<type>".to_owned(),
                Capability::HttpFetch(_) => "http:fetch:<host>".to_owned(),
                Capability::Redirect(_) => "redirect:<host>".to_owned(),
                Capability::PackageCall(_) => "package:call:<id>".to_owned(),
                Capability::VisitorRead
                | Capability::Records
                | Capability::MailSend
                | Capability::Jobs
                | Capability::VisitsRead
                | Capability::PageHead
                | Capability::PagePieces
                | Capability::MediaRead
                | Capability::MediaPublic
                | Capability::MediaWrite
                | Capability::ContentMeta
                | Capability::AccountsSignIn
                | Capability::ContentDates
                | Capability::ContentVisible
                | Capability::TranslationsPublish
                | Capability::ContentPreview
                | Capability::PageInspect
                | Capability::Uploads
                | Capability::ClientSignals
                | Capability::ClientAddress
                | Capability::VisitorContact
                | Capability::VisitorGuest
                | Capability::VisitorReturning
                | Capability::FilesGrant
                | Capability::Consent
                | Capability::SiteGate
                | Capability::RedirectsRules
                | Capability::LinksShort
                | Capability::SiteFiles
                | Capability::SitemapPages
                | Capability::CardsVisible
                | Capability::AccountsObserve
                | Capability::AccountsAsk
                | Capability::HttpFetchConfigured
                | Capability::Connections
                | Capability::LinksResults
                | Capability::AccountsRoles => capability.to_string(),
            })
            .collect()
    }

    fn every_accepted_name() -> Vec<String> {
        let mut names = Vec::new();
        names.extend(accepted(&manifest_with("probe_key = 1\n")));
        names.extend(accepted(&manifest_with(
            "[[hooks]]\nname = \"entity.saved\"\nprobe_key = 1\n",
        )));
        names.extend(accepted(&manifest_with(
            "[[routes]]\nmethod = \"GET\"\npath = \"\"\npermission = \"plugin.probe.view\"\nprobe_key = 1\n",
        )));
        names.extend(accepted(&manifest_with(
            "[[routes]]\nmethod = \"PROBE\"\npath = \"\"\npermission = \"plugin.probe.view\"\n",
        )));
        names.extend(accepted(&manifest_with(
            "[[permissions]]\nid = \"plugin.probe.view\"\ntitle = \"View\"\nprobe_key = 1\n",
        )));
        names.extend(accepted(&manifest_with(
            "[config.greeting]\ntype = \"string\"\ntitle = \"Greeting\"\nprobe_key = 1\n",
        )));
        names.extend(accepted(&manifest_with(
            "[config.greeting]\ntype = \"probe\"\ntitle = \"Greeting\"\n",
        )));
        for section in [
            "[records.orders]\nprobe_key = 1\n",
            "[records.orders]\nindexes = { total = \"probe\" }\n",
            "[[schedules]]\nname = \"x\"\nprobe_key = 1\n",
            "[[pieces]]\nname = \"x\"\ntitle = \"X\"\ncache = \"page\"\nprobe_key = 1\n",
            "[[pieces]]\nname = \"x\"\ntitle = \"X\"\ncache = \"probe\"\n",
            "[[routes]]\nmethod = \"GET\"\npath = \"\"\naudience = \"probe\"\n",
            "[[actions]]\nname = \"x\"\nprobe_key = 1\n",
            "[[filters]]\nname = \"x\"\nprobe_key = 1\n",
            "[[filter_handlers]]\npackage = \"x\"\nprobe_key = 1\n",
            "[[connections]]\nname = \"x\"\nprobe_key = 1\n",
            "[[panels]]\nname = \"x\"\nprobe_key = 1\n",
            "[[cards]]\nname = \"x\"\nprobe_key = 1\n",
            "[[list_columns]]\nname = \"x\"\nprobe_key = 1\n",
            "[[list_actions]]\nname = \"x\"\nprobe_key = 1\n",
            "[[account_pages]]\ntitle = \"X\"\nprobe_key = 1\n",
            "[[measures]]\nname = \"x\"\nprobe_key = 1\n",
            "[[measures]]\nname = \"x\"\nwhat = \"probe\"\n",
            "[[redirect_rules]]\npattern = \"/x\"\nprobe_key = 1\n",
            "[[redirect_rules]]\npattern = \"/x\"\nkind = \"probe\"\n",
            "[[content_types]]\nname = \"x\"\nprobe_key = 1\n",
            "[[content_types]]\nname = \"x\"\nlabel = \"X\"\n[[content_types.fields]]\nname = \"x\"\nprobe_key = 1\n",
            "[[content_types]]\nname = \"x\"\nlabel = \"X\"\n[[content_types.fields]]\nname = \"x\"\ntype = \"probe\"\n",
            "[[slots]]\npackage = \"x\"\nprobe_key = 1\n",
        ] {
            names.extend(accepted(&manifest_with(section)));
        }
        names.extend(capability_forms());
        names.sort();
        names.dedup();
        names
    }

    #[test]
    fn every_manifest_key_and_capability_is_documented() {
        let names = every_accepted_name();
        for expected in [
            "id",
            "routes",
            "priority",
            "permission",
            "GET",
            "boolean",
            "kv",
        ] {
            assert!(
                names.iter().any(|n| n == expected),
                "{expected} in {names:?}"
            );
        }
        for (file, text) in [
            ("docs/plugins/authoring.md", AUTHORING_GUIDE),
            ("docs/plugins/manifest.md", MANIFEST_REFERENCE),
        ] {
            let missing: Vec<&String> = names
                .iter()
                .filter(|name| !text.contains(&format!("`{name}`")))
                .collect();
            assert!(missing.is_empty(), "{file} does not mention {missing:?}");
        }
    }

    #[test]
    fn documented_capabilities_parse() {
        for form in capability_forms() {
            let example = form
                .replace("<type>", "content")
                .replace("<id>", "tickets")
                .replace("<host>", "api.example.com");
            example.parse::<Capability>().expect(&example);
        }
    }

    #[test]
    fn the_complete_example_manifest_is_valid() {
        let reference = MANIFEST_REFERENCE.replace("\r\n", "\n");
        let section = reference
            .split_once("## Complete example")
            .expect("a complete example section")
            .1;
        let example = section
            .split_once("```toml\n")
            .and_then(|(_, rest)| rest.split_once("```"))
            .expect("a toml block")
            .0;
        let manifest = Manifest::parse(example.as_bytes()).expect("the example is valid");
        assert!(!manifest.routes.is_empty() && !manifest.permissions.is_empty());
        assert!(!manifest.hooks.is_empty() && !manifest.config.is_empty());
    }
}
