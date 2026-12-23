//! Property-based tests of the security-relevant parsers and checks, each against an
//! independent oracle where one exists: manifest parsing, capability parsing and
//! matching, the outbound-destination (SSRF) check, the UI document validator and the
//! dependency resolver. (Archive unpacking and signature verification are covered by the
//! properties in `src/package.rs`, which need private access.)

use std::collections::{BTreeMap, BTreeSet};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use corlith_core::Identifier;
use corlith_plugin::deps::{self, Graph, Node, Problem};
use corlith_plugin::manifest::{HookSubscription, Method, PermissionSpec, Route, check_route_path};
use corlith_plugin::net::{check_resolved, check_url, is_public};
use corlith_plugin::ui::check_href;
use corlith_plugin::{Capability, HostName, Manifest, UiDocument};
use proptest::prelude::*;
use semver::{Version, VersionReq};

// ---------------------------------------------------------------------------------------
// Manifests

const VALID: &str = r#"id = "demo"
name = "Demo"
version = "1.2.3"
api_version = "0.3"
capabilities = ["log", "kv", "http:fetch:api.example.com"]
dependencies = { base = "^1.2" }

[[hooks]]
name = "page.props"
priority = 10

[[routes]]
method = "GET"
path = "items/{id}"
permission = "plugin.demo.view"

[[permissions]]
id = "plugin.demo.view"
title = "View"
"#;

fn identifier() -> impl Strategy<Value = String> {
    "[a-z][a-z0-9_]{0,10}"
}

fn capability() -> impl Strategy<Value = Capability> {
    prop_oneof![
        Just("log".to_owned()),
        Just("kv".to_owned()),
        Just("config:read".to_owned()),
        identifier().prop_map(|t| format!("entity:read:{t}")),
        identifier().prop_map(|t| format!("entity:write:{t}")),
        "[a-z]{1,8}\\.(example|test-site)\\.(com|org)".prop_map(|h| format!("http:fetch:{h}")),
    ]
    .prop_map(|text| text.parse().expect("generated capabilities are valid"))
}

fn requirement() -> impl Strategy<Value = VersionReq> {
    prop_oneof![
        Just("^1.2"),
        Just("~0.3"),
        Just("*"),
        Just(">=1, <2"),
        Just("=2.0.0"),
        Just("^0.0.4"),
    ]
    .prop_map(|text| VersionReq::parse(text).expect("valid requirement"))
}

/// Valid manifests, built field by field.
fn manifest() -> impl Strategy<Value = Manifest> {
    (
        identifier(),
        "[A-Za-z][A-Za-z0-9 ]{0,20}",
        (0u64..20, 0u64..20, 0u64..20),
        prop::sample::select(vec!["0.1", "0.2", "0.3"]),
        prop::collection::btree_set(capability(), 0..6),
        prop::collection::btree_map("[a-z]{1,6}\\.[a-z]{1,6}", -1000i32..=1000, 0..5),
        prop::collection::btree_set("[a-z]{1,6}(/\\{[a-z]{1,4}\\}|/[a-z0-9_-]{1,5}){0,3}", 0..4),
        prop::collection::btree_map(identifier(), requirement(), 0..4),
    )
        .prop_map(
            |(id, name, (major, minor, patch), api, capabilities, hooks, paths, dependencies)| {
                let id = Identifier::new(id).expect("identifier");
                let permission = format!("plugin.{id}.view");
                Manifest {
                    name: name.trim().to_owned() + "x",
                    version: Version::new(major, minor, patch),
                    description: String::new(),
                    author: String::new(),
                    license: String::new(),
                    api_version: api.to_owned(),
                    capabilities: capabilities.into_iter().collect(),
                    hooks: hooks
                        .into_iter()
                        .map(|(name, priority)| HookSubscription { name, priority })
                        .collect(),
                    routes: paths
                        .into_iter()
                        .map(|path| Route::admin(Method::Get, path, permission.clone()))
                        .collect(),
                    permissions: vec![PermissionSpec {
                        id: permission,
                        title: "View".to_owned(),
                        description: String::new(),
                        restricted: false,
                    }],
                    dependencies: dependencies
                        .into_iter()
                        .filter(|(dependency, _)| *dependency != id.as_str())
                        .map(|(dependency, req)| (Identifier::new(dependency).expect("name"), req))
                        .collect(),
                    security_critical: patch % 2 == 0,
                    ..Manifest::new(id, Version::new(0, 0, 0))
                }
            },
        )
}

/// What every accepted manifest guarantees, whatever text produced it.
fn assert_manifest_invariants(manifest: &Manifest) -> Result<(), TestCaseError> {
    prop_assert!(manifest.interface().is_ok());
    prop_assert!(!manifest.name.trim().is_empty());
    prop_assert!(!manifest.dependencies.contains_key(&manifest.id));
    prop_assert!(manifest.capabilities.len() <= 64);
    let prefix = manifest.permission_prefix();
    for permission in &manifest.permissions {
        prop_assert!(permission.id.starts_with(&prefix));
    }
    let own: BTreeSet<&str> = manifest.permissions.iter().map(|p| p.id.as_str()).collect();
    for route in &manifest.routes {
        prop_assert!(check_route_path(&route.path).is_ok());
        prop_assert!(
            !route.permission.starts_with("plugin.") || own.contains(route.permission.as_str())
        );
    }
    for hook in &manifest.hooks {
        prop_assert!((-1000..=1000).contains(&hook.priority));
    }
    for text in [&manifest.name, &manifest.description, &manifest.author] {
        prop_assert!(!text.chars().any(char::is_control));
    }
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn manifest_parsing_never_panics_on_bytes(bytes in prop::collection::vec(any::<u8>(), 0..2048)) {
        if let Ok(manifest) = Manifest::parse(&bytes) {
            assert_manifest_invariants(&manifest)?;
        }
    }

    /// Random edits of a valid manifest: parse never panics, and whatever is accepted
    /// still satisfies every invariant.
    #[test]
    fn mutated_manifests_are_accepted_only_when_valid(
        edits in prop::collection::vec(
            (any::<prop::sample::Index>(), 0u8..3, prop::sample::select(vec![
                "\"", "=", "[", "]", "{", "}", "\n", "..", "/", ":", "*", "plugin.other.", "\u{202e}",
                "0.3", "-", "9999999", "x", ",", "#",
            ])),
            1..6,
        ),
    ) {
        let mut text = VALID.to_owned();
        for (index, operation, fragment) in edits {
            let mut at = index.index(text.len() + 1);
            while !text.is_char_boundary(at) {
                at -= 1;
            }
            match operation {
                0 => text.insert_str(at, fragment),
                1 => {
                    let mut end = (at + fragment.len()).min(text.len());
                    while !text.is_char_boundary(end) {
                        end -= 1;
                    }
                    text.replace_range(at..end, "");
                }
                _ => {
                    let mut end = (at + fragment.len()).min(text.len());
                    while !text.is_char_boundary(end) {
                        end -= 1;
                    }
                    text.replace_range(at..end, fragment);
                }
            }
        }
        match Manifest::parse(text.as_bytes()) {
            Ok(manifest) => assert_manifest_invariants(&manifest)?,
            Err(error) => prop_assert_eq!(error.status(), 422, "{}", error),
        }
    }

    #[test]
    fn manifests_round_trip_through_toml(manifest in manifest()) {
        let text = toml::to_string(&manifest).expect("serializes");
        let parsed = Manifest::parse(text.as_bytes())
            .map_err(|error| TestCaseError::fail(format!("{error}\n{text}")))?;
        prop_assert_eq!(&parsed, &manifest);
        assert_manifest_invariants(&parsed)?;
    }

    #[test]
    fn invalid_fields_are_errors_not_panics(
        manifest in manifest(),
        field in 0usize..7,
        junk in "[^a-z]{1,4}",
    ) {
        let mut text = toml::to_string(&manifest).expect("serializes");
        let broken = match field {
            0 => text.replacen(&format!("id = \"{}\"", manifest.id), &format!("id = \"{junk}{}\"", manifest.id), 1),
            1 => text.replacen("api_version = \"0.", "api_version = \"9.", 1),
            2 => { text.push_str("\nunknown_key = 1\n"); text }
            3 => text.replacen(&manifest.version.to_string(), &format!("{junk}x"), 1),
            4 => { text.push_str(&format!("\n[[hooks]]\nname = \"a.b\"\npriority = {}\n", 5000 + junk.len())); text }
            5 => { text.push_str("\n[[routes]]\nmethod = \"GET\"\npath = \"../admin\"\npermission = \"content.view\"\n"); text }
            _ => format!("dependencies = {{ {} = \"*\" }}\n{text}", manifest.id),
        };
        // Some replacements are no-ops (e.g. the version string appears nowhere else).
        if broken != toml::to_string(&manifest).expect("serializes") {
            let error = Manifest::parse(broken.as_bytes()).expect_err("must be refused");
            prop_assert_eq!(error.status(), 422);
        }
    }
}

// ---------------------------------------------------------------------------------------
// Capabilities

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    /// Any string: no panic; accepted strings are canonical and round-trip.
    #[test]
    fn capability_parsing_is_canonical(text in "\\PC{0,40}|(log|kv|config|entity|http)(:[a-z.:*A-Z0-9-]{0,20}){0,3}") {
        if let Ok(capability) = text.parse::<Capability>() {
            prop_assert_eq!(capability.to_string(), text.clone());
            let json = serde_json::to_string(&capability).expect("serializes");
            prop_assert_eq!(serde_json::from_str::<Capability>(&json).expect("parses"), capability);
        }
    }

    /// Matching is exact: a grant covers a request iff they are the same capability.
    #[test]
    fn capability_matching_is_exact(granted in capability(), requested in capability()) {
        let set: BTreeSet<Capability> = [granted.clone()].into();
        prop_assert_eq!(set.contains(&requested), granted.to_string() == requested.to_string());
    }

    /// Host names never accept anything that is an IP address in any spelling.
    #[test]
    fn host_names_never_accept_ip_literals(a in any::<u8>(), b in any::<u8>(), c in any::<u8>(), d in any::<u8>(), v6 in any::<u128>()) {
        let v4 = Ipv4Addr::new(a, b, c, d);
        for spelled in [
            v4.to_string(),
            u32::from(v4).to_string(),
            format!("0x{:x}", u32::from(v4)),
            format!("{a}.{}", u32::from_be_bytes([0, b, c, d])),
            format!("0{a:o}.0{b:o}.0{c:o}.0{d:o}"),
            Ipv6Addr::from(v6).to_string(),
            format!("[{}]", Ipv6Addr::from(v6)),
        ] {
            prop_assert!(HostName::new(spelled.clone()).is_err(), "{spelled}");
        }
    }
}

// ---------------------------------------------------------------------------------------
// The outbound-destination (SSRF) check, against an independent table of blocked ranges.

const BLOCKED_V4: &[(u32, u8)] = &[
    (0x0000_0000, 8),  // 0.0.0.0/8
    (0x0a00_0000, 8),  // 10/8
    (0x6440_0000, 10), // 100.64/10
    (0x7f00_0000, 8),  // 127/8
    (0xa9fe_0000, 16), // 169.254/16
    (0xac10_0000, 12), // 172.16/12
    (0xc000_0000, 24), // 192.0.0/24
    (0xc000_0200, 24), // 192.0.2/24
    (0xc058_6300, 24), // 192.88.99/24
    (0xc0a8_0000, 16), // 192.168/16
    (0xc612_0000, 15), // 198.18/15
    (0xc633_6400, 24), // 198.51.100/24
    (0xcb00_7100, 24), // 203.0.113/24
    (0xe000_0000, 4),  // 224/4 multicast
    (0xf000_0000, 4),  // 240/4 reserved + broadcast
];

fn in_v4(ip: u32, (network, prefix): (u32, u8)) -> bool {
    let mask = if prefix == 0 {
        0
    } else {
        u32::MAX << (32 - prefix)
    };
    ip & mask == network
}

fn blocked_v4(ip: Ipv4Addr) -> bool {
    BLOCKED_V4.iter().any(|range| in_v4(u32::from(ip), *range))
}

const BLOCKED_V6: &[(u128, u8)] = &[
    (0, 16),                           // ::/16 (unspecified, loopback, v4-compatible…)
    (0x0100_0000_0000_0000 << 64, 64), // 100::/64 discard
    (0x2001_0000 << 96, 23),           // 2001::/23 IETF protocol assignments
    (0x2001_0db8 << 96, 32),           // documentation
    (0xfc00 << 112, 7),                // unique local
    (0xfe80 << 112, 10),               // link-local
    (0xfec0 << 112, 10),               // site-local
    (0xff00 << 112, 8),                // multicast
];

fn in_v6(ip: u128, (network, prefix): (u128, u8)) -> bool {
    let mask = if prefix == 0 {
        0
    } else {
        u128::MAX << (128 - prefix)
    };
    ip & mask == network
}

/// The IPv4 address an IPv6 address carries in a form that routes to it.
fn embedded(ip: Ipv6Addr) -> Option<Ipv4Addr> {
    let bits = u128::from(ip);
    let low = Ipv4Addr::from(bits as u32);
    if in_v6(bits, (0xffff << 32, 96)) || in_v6(bits, (0x0064_ff9b << 96, 96)) {
        Some(low)
    } else if in_v6(bits, (0x2002 << 112, 16)) {
        Some(Ipv4Addr::from((bits >> 80) as u32))
    } else {
        None
    }
}

fn blocked_v6(ip: Ipv6Addr) -> bool {
    match embedded(ip) {
        Some(v4) => blocked_v4(v4),
        None => BLOCKED_V6.iter().any(|range| in_v6(u128::from(ip), *range)),
    }
}

fn blocked_v4_address() -> impl Strategy<Value = Ipv4Addr> {
    (prop::sample::select(BLOCKED_V4.to_vec()), any::<u32>()).prop_map(
        |((network, prefix), noise)| {
            let host = if prefix == 32 {
                0
            } else {
                noise & (u32::MAX >> prefix)
            };
            Ipv4Addr::from(network | host)
        },
    )
}

fn allowlist() -> BTreeSet<HostName> {
    [HostName::new("api.example.com").expect("host")].into()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2048))]

    /// The classifier agrees exactly with the reference table for every IPv4 address.
    #[test]
    fn ipv4_classification_matches_the_reference(bits in any::<u32>()) {
        let ip = Ipv4Addr::from(bits);
        prop_assert_eq!(is_public(IpAddr::V4(ip)), !blocked_v4(ip), "{}", ip);
    }

    /// …and for every IPv6 address, including those embedding IPv4.
    #[test]
    fn ipv6_classification_matches_the_reference(bits in any::<u128>()) {
        let ip = Ipv6Addr::from(bits);
        prop_assert_eq!(is_public(IpAddr::V6(ip)), !blocked_v6(ip), "{}", ip);
    }

    /// No blocked IPv4 address is allowed in any IPv6 form that reaches it, nor among
    /// otherwise public resolved addresses, nor as a URL host in any spelling.
    #[test]
    fn blocked_addresses_are_never_allowed(ip in blocked_v4_address(), public_bits in any::<u32>()) {
        let [a, b, c, d] = ip.octets();
        let bits = u32::from(ip);
        for form in [
            IpAddr::V4(ip),
            IpAddr::V6(ip.to_ipv6_mapped()),
            IpAddr::V6(ip.to_ipv6_compatible()),
            IpAddr::V6(Ipv6Addr::from((0x0064_ff9b_u128 << 96) | u128::from(bits))),
            IpAddr::V6(Ipv6Addr::from((0x2002_u128 << 112) | (u128::from(bits) << 80))),
        ] {
            prop_assert!(!is_public(form), "{form} allowed");
            let public = IpAddr::V4(Ipv4Addr::from(public_bits));
            prop_assert!(check_resolved(&[public, form]).is_err());
            prop_assert!(check_resolved(&[form, public]).is_err());
        }
        for host in [
            ip.to_string(),
            bits.to_string(),
            format!("0x{bits:x}"),
            format!("0x{bits:X}"),
            format!("0{a:o}.0{b:o}.0{c:o}.0{d:o}"),
            format!("{a}.{}", u32::from_be_bytes([0, b, c, d])),
            format!("{a}.{b}.{}", u16::from_be_bytes([c, d])),
            format!("[{}]", ip.to_ipv6_mapped()),
            format!("[::ffff:{ip}]"),
            format!("{ip}."),
            format!("%{a:02x}.{b}.{c}.{d}"),
        ] {
            for scheme in ["https", "http"] {
                let url = format!("{scheme}://{host}/x");
                prop_assert!(check_url(&url, &allowlist(), true).is_err(), "{url} allowed");
            }
        }
    }

    /// Only the exact allow-listed host, on the default port, without credentials, passes.
    #[test]
    fn urls_pass_only_for_the_exact_allowlisted_host(
        prefix in "[a-z]{0,3}\\.?",
        suffix in "\\.?[a-z]{0,3}",
        port in prop::option::of(1u16..),
        user in prop::option::of("[a-z]{1,4}(:[a-z]{1,4})?"),
        path in "(/[a-zA-Z0-9._~-]{0,6}){0,3}",
    ) {
        let host = format!("{prefix}api.example.com{suffix}");
        let authority = match (&user, port) {
            (Some(user), Some(port)) => format!("{user}@{host}:{port}"),
            (Some(user), None) => format!("{user}@{host}"),
            (None, Some(port)) => format!("{host}:{port}"),
            (None, None) => host.clone(),
        };
        let url = format!("https://{authority}{path}");
        let allowed = check_url(&url, &allowlist(), false).is_ok();
        let expected = prefix.is_empty()
            && suffix.is_empty()
            && user.is_none()
            && port.is_none_or(|port| port == 443);
        prop_assert_eq!(allowed, expected, "{}", url);
    }
}

// ---------------------------------------------------------------------------------------
// UI documents

const MOUNT: &str = "/plugins/demo/";

fn href() -> impl Strategy<Value = String> {
    prop_oneof![
        "[a-z0-9._~/-]{0,20}(\\?[a-z=&]{0,6})?(#[a-z]{0,4})?",
        "(/plugins/demo/|/plugins/other/|/|//|\\.\\./|\\./|javascript:|data:|https://evil.example/|%2e%2e/|\\\\)[a-z0-9./%:\\\\-]{0,16}",
        "\\PC{0,12}",
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2048))]

    /// Any accepted link, resolved by a real URL parser against a page of the plugin,
    /// stays on the same origin and inside the plugin's mount.
    #[test]
    fn accepted_links_stay_inside_the_mount(href in href()) {
        if check_href(&href, MOUNT).is_ok() {
            let base = reqwest::Url::parse("https://site.example/plugins/demo/items/7")
                .expect("base");
            let resolved = base.join(&href).map_err(|error| TestCaseError::fail(format!("{href:?}: {error}")))?;
            prop_assert_eq!(resolved.origin(), base.origin(), "{:?}", href);
            prop_assert!(resolved.path().starts_with(MOUNT), "{:?} -> {}", href, resolved);
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn ui_parsing_never_panics(bytes in prop::collection::vec(any::<u8>(), 0..1024)) {
        let _ = UiDocument::parse(&bytes, MOUNT);
    }

    /// Generated documents (nested, with hostile links): accepted ones re-serialize to an
    /// equal document, every form action satisfies `check_href`, and a real URL parser resolves
    /// every link to this site or, only where the link says `https://` itself, to another one.
    #[test]
    fn accepted_documents_round_trip(
        title in "\\PC{0,20}",
        links in prop::collection::vec((href(), "\\PC{0,8}"), 0..4),
        actions in prop::collection::vec(href(), 0..2),
        depth in 0usize..12,
    ) {
        use corlith_plugin::ui::{Form, UiNode};
        let mut body: Vec<UiNode> = links
            .iter()
            .map(|(href, text)| UiNode::link(text.clone(), href.clone()))
            .collect();
        body.extend(actions.iter().map(|action| UiNode::Form(Form::new(action.clone(), "Go"))));
        for _ in 0..depth {
            body = vec![UiNode::section(None, body)];
        }
        let mut document = UiDocument::new(title);
        document.body = body;
        let bytes = serde_json::to_vec(&document).expect("serializes");
        if let Ok(parsed) = UiDocument::parse(&bytes, MOUNT) {
            prop_assert_eq!(&parsed, &document);
            prop_assert!(depth <= corlith_plugin::ui::MAX_DEPTH);
            for (href, _) in &links {
                let base = reqwest::Url::parse("https://site.example/plugins/demo/items/7")
                    .expect("base");
                let resolved = base.join(href).map_err(|error| TestCaseError::fail(format!("{href:?}: {error}")))?;
                prop_assert_eq!(resolved.scheme(), "https", "{:?}", href);
                prop_assert!(
                    resolved.origin() == base.origin() || href.starts_with("https://"),
                    "{:?} -> {}", href, resolved
                );
            }
            for action in &actions {
                prop_assert!(check_href(action, MOUNT).is_ok());
            }
        }
    }
}

// ---------------------------------------------------------------------------------------
// The dependency resolver, against brute-force reference answers.

const NAMES: [&str; 6] = ["a", "b", "c", "d", "e", "f"];

fn graph() -> impl Strategy<Value = Graph> {
    prop::collection::vec(
        (
            prop::bool::weighted(0.8),
            (0u64..3, 0u64..4),
            prop::bool::ANY,
            prop::collection::btree_map(0usize..6, requirement(), 0..3),
        ),
        6,
    )
    .prop_map(|nodes| {
        nodes
            .into_iter()
            .enumerate()
            .filter(|(_, (installed, ..))| *installed)
            .map(|(index, (_, (major, minor), enabled, deps))| {
                (
                    Identifier::new(NAMES[index]).expect("name"),
                    Node {
                        version: Version::new(major, minor, 0),
                        enabled,
                        dependencies: deps
                            .into_iter()
                            .map(|(dep, req)| (Identifier::new(NAMES[dep]).expect("name"), req))
                            .collect(),
                    },
                )
            })
            .collect()
    })
}

/// Whether `id` can reach itself along dependency edges between installed packages.
fn on_cycle(graph: &Graph, id: &Identifier) -> bool {
    let mut seen = BTreeSet::new();
    let mut stack: Vec<&Identifier> = graph
        .get(id)
        .map(|node| node.dependencies.keys().collect())
        .unwrap_or_default();
    while let Some(next) = stack.pop() {
        if next == id {
            return true;
        }
        if seen.insert(next.clone())
            && let Some(node) = graph.get(next)
        {
            stack.extend(node.dependencies.keys());
        }
    }
    false
}

fn satisfied(graph: &Graph, deps: &BTreeMap<Identifier, VersionReq>) -> bool {
    deps.iter().all(|(dep, req)| {
        graph
            .get(dep)
            .is_some_and(|node| node.enabled && req.matches(&node.version))
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(1024))]

    #[test]
    fn enable_is_allowed_exactly_when_dependencies_are_met(graph in graph(), pick in 0usize..6) {
        let id = Identifier::new(NAMES[pick]).expect("name");
        let result = deps::check_enable(&graph, &id);
        let expected = graph
            .get(&id)
            .is_some_and(|node| !on_cycle(&graph, &id) && satisfied(&graph, &node.dependencies));
        prop_assert_eq!(result.is_ok(), expected, "{:?}", result);
        if let Err(problems) = result {
            prop_assert!(!problems.is_empty());
            let cycle = problems.iter().any(|p| matches!(p, Problem::Cycle(_)));
            prop_assert_eq!(cycle, on_cycle(&graph, &id));
            if let Some(Problem::Cycle(path)) = problems.iter().find(|p| matches!(p, Problem::Cycle(_))) {
                prop_assert_eq!(path.first(), Some(&id));
                prop_assert_eq!(path.last(), Some(&id));
                for pair in path.windows(2) {
                    prop_assert!(graph[&pair[0]].dependencies.contains_key(&pair[1]));
                }
            }
        }
    }

    #[test]
    fn stop_is_refused_exactly_for_enabled_dependents(graph in graph(), pick in 0usize..6) {
        let id = Identifier::new(NAMES[pick]).expect("name");
        let expected: Vec<Identifier> = graph
            .iter()
            .filter(|(other, node)| **other != id && node.enabled && node.dependencies.contains_key(&id))
            .map(|(other, _)| other.clone())
            .collect();
        let reported: Vec<Identifier> = match deps::check_stop(&graph, &id) {
            Ok(()) => Vec::new(),
            Err(problems) => problems
                .into_iter()
                .map(|problem| match problem {
                    Problem::EnabledDependent { dependent } => dependent,
                    other => panic!("unexpected {other:?}"),
                })
                .collect(),
        };
        prop_assert_eq!(reported, expected);
    }

    /// An accepted replacement leaves every enabled dependent satisfied, closes no cycle,
    /// and (if it is to run) has its own dependencies met; refusals have a reason.
    #[test]
    fn replacements_never_break_dependents(
        graph in graph(),
        pick in 0usize..6,
        version in (0u64..3, 0u64..4),
        enabled in prop::bool::ANY,
        new_deps in prop::collection::btree_map(0usize..6, requirement(), 0..3),
    ) {
        let id = Identifier::new(NAMES[pick]).expect("name");
        let candidate = Node {
            version: Version::new(version.0, version.1, 0),
            enabled,
            dependencies: new_deps
                .into_iter()
                .map(|(dep, req)| (Identifier::new(NAMES[dep]).expect("name"), req))
                .filter(|(dep, _)| *dep != id)
                .collect(),
        };
        let mut next = graph.clone();
        next.insert(id.clone(), candidate.clone());
        let dependents_ok = next.iter().all(|(other, node)| {
            *other == id
                || !node.enabled
                || node.dependencies.get(&id).is_none_or(|req| candidate.enabled && req.matches(&candidate.version))
        });
        let expected = !on_cycle(&next, &id)
            && dependents_ok
            && (!candidate.enabled || satisfied(&next, &candidate.dependencies));
        let result = deps::check_replace(&graph, &id, candidate);
        prop_assert_eq!(result.is_ok(), expected, "{:?}", result);
    }

    /// The start order lists enabled packages once each, every enabled dependency first;
    /// an enabled package is left out only if one of its enabled dependencies is (which
    /// happens exactly for chains into a cycle of enabled packages).
    #[test]
    fn start_order_respects_dependencies(graph in graph()) {
        let order = deps::start_order(&graph);
        let unique: BTreeSet<&Identifier> = order.iter().collect();
        prop_assert_eq!(unique.len(), order.len());
        let enabled_deps = |id: &Identifier| -> Vec<Identifier> {
            graph[id]
                .dependencies
                .keys()
                .filter(|dependency| graph.get(*dependency).is_some_and(|dep| dep.enabled))
                .cloned()
                .collect()
        };
        for (position, id) in order.iter().enumerate() {
            prop_assert!(graph[id].enabled);
            for dependency in enabled_deps(id) {
                let before = order[..position].contains(&dependency);
                prop_assert!(before, "{} started before its dependency {}", id, dependency);
            }
        }
        for (id, node) in &graph {
            if node.enabled && !unique.contains(id) {
                prop_assert!(
                    enabled_deps(id).iter().any(|dependency| !unique.contains(dependency)),
                    "{} was left out without a blocked dependency", id
                );
                prop_assert!(on_cycle(&graph, id) || enabled_deps(id).iter().any(|d| on_cycle(&graph, d) || !unique.contains(d)));
            }
        }
    }
}

/// Each property above is only meaningful if its generator also produces inputs that are
/// accepted; check the acceptance rates so a generator change cannot make one vacuous.
#[test]
fn generators_reach_accepted_inputs() {
    use proptest::strategy::ValueTree;
    use proptest::test_runner::TestRunner;
    fn rate<T: std::fmt::Debug>(
        strategy: impl Strategy<Value = T>,
        accept: impl Fn(&T) -> bool,
    ) -> usize {
        let mut runner = TestRunner::deterministic();
        (0..500)
            .filter(|_| accept(&strategy.new_tree(&mut runner).expect("tree").current()))
            .count()
    }
    let links = rate(href(), |href| check_href(href, MOUNT).is_ok());
    assert!(links >= 100, "only {links}/500 links accepted");
    let capabilities = rate(
        "\\PC{0,40}|(log|kv|config|entity|http)(:[a-z.:*A-Z0-9-]{0,20}){0,3}",
        |text: &String| text.parse::<Capability>().is_ok(),
    );
    assert!(
        capabilities >= 10,
        "only {capabilities}/500 capabilities accepted"
    );
    let enables = rate((graph(), 0usize..6), |(graph, pick)| {
        deps::check_enable(graph, &Identifier::new(NAMES[*pick]).expect("name")).is_ok()
    });
    assert!(enables >= 50, "only {enables}/500 enables allowed");
    let blocked = rate((graph(), 0usize..6), |(graph, pick)| {
        deps::check_stop(graph, &Identifier::new(NAMES[*pick]).expect("name")).is_err()
    });
    assert!(blocked >= 25, "only {blocked}/500 stops refused");
}
