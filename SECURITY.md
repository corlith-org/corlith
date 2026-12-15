# Security policy

Corlith is pre-release software. Do not run it in production yet.

## Reporting a vulnerability

Please report suspected vulnerabilities privately to the maintainers rather than opening a
public issue. A dedicated reporting address will be published before the first release.

Sandbox escapes, capability bypasses and signature-verification flaws in the plugin system
are treated as the highest severity class.

## Plugin trust model

Third-party plugins are WebAssembly components executed in a sandbox with no ambient
authority. See `docs/ARCHITECTURE.md` ("Extension model") for the capability, signing and
resource-limit design.
