### What an administrator is told about a package: manifest problems, the consent screen's sentences, grants and settings.

plugin-manifest-too-large = plugin.toml exceeds { NUMBER($max, useGrouping: "false") } bytes
plugin-manifest-not-utf8 = plugin.toml is not UTF-8
plugin-id-too-long = must be at most { $max } characters
plugin-id-too-long-for-namespace = plugin ids are at most { $max } characters
plugin-theme-only = only a package of `kind = "theme"` declares `[theme]`
plugin-theme-needs-spec = a theme package declares `[theme]`
plugin-theme-no-code = a theme package runs no code: it cannot declare capabilities, hooks, routes, permissions, settings, dependencies or security_critical
plugin-catalogues-count = at most { $max } catalogues may be declared
plugin-catalogue-language = must be a lower-case language code
plugin-catalogue-path = must be the path of a `.ftl` file among the package's assets
plugin-dependency-self = a package cannot depend on itself
plugin-dependencies-count = at most { $max } dependencies
plugin-capability-twice = `{ $capability }` is listed twice
plugin-capabilities-count = at most { $max } capabilities
plugin-hook-name-invalid = `{ $hook }` is not a valid hook name
plugin-hook-twice = `{ $hook }` is listed twice
plugin-hook-priority = priority of `{ $hook }` must be within { $min }..={ $max }
plugin-hooks-count = at most { $max } hooks
plugin-permission-id = `{ $id }` must be a valid permission id starting with `{ $prefix }`
plugin-permission-twice = `{ $id }` is declared twice
plugin-permissions-count = at most { $max } permissions
plugin-route-path = path `{ $path }`: { $why }
plugin-route-twice = `{ $method } { $path }` is declared twice
plugin-route-needs-permission = `{ $method } { $path }` must name a permission
plugin-route-permission-invalid = `{ $id }` is not a valid permission id
plugin-route-permission-foreign = `{ $id }` is a plugin permission this plugin does not declare
plugin-route-permission-missing = route permission `{ $id }` does not exist
plugin-routes-count = at most { $max } routes
plugin-config-default-type = default of `{ $key }` does not match its type
plugin-config-entries-count = at most { $max } config entries
plugin-config-unknown = `{ $key }` is not a setting of plugin `{ $plugin }`
plugin-config-type = `{ $key }` must be of type { $kind }
plugin-config-required = required setting `{ $key }` has no valid value
plugin-text-empty = must not be empty
plugin-text-too-long = must be at most { NUMBER($max, useGrouping: "false") } bytes
plugin-text-control = must not contain control or bidirectional-override characters
plugin-fetch-method = unsupported HTTP method
plugin-key-hex-expected = expected 64 hex characters
plugin-key-hex-digits = a publisher key is 64 hex digits
plugin-ledger-key-short = the publisher ledger key must be at least { $min } bytes
plugin-ledger-key-not-hex = the publisher ledger key is not hex
plugin-grant-unrequested = not requested by the plugin: { $capabilities }
plugin-grant-missing = the plugin requires these capabilities and cannot start without them: { $capabilities }
plugin-interface-mismatch = plugin.toml declares api_version { $api_version } ({ $declared }), but the component was built against { $built }
plugin-capability-invalid = `{ $value }` is not a valid capability: { $why }
plugin-capability-log = Write messages to the site log.
plugin-capability-kv = Store and read its own private key/value data.
plugin-capability-entity-read = Read every `{ $entity_type }` entity, including unpublished ones.
plugin-capability-entity-write = Create, change and delete `{ $entity_type }` entities.
plugin-capability-config-read = Read its own configuration settings.
plugin-capability-http-fetch = Send data to and receive data from https://{ $host }.
plugin-capability-visitor-read = See who each visitor is: their account id and roles in the access checks and listings it subscribes to, what they search for and filter by in those listings, and their menu on every page.
plugin-hook-needs-capability = hook `{ $hook }` delivers data that needs the `{ $capability }` capability
plugin-hook-unavailable = hook `{ $hook }` is not available to plugins (no module classifies what it carries)
plugin-hook-description = { $data ->
        [entity] Receives `{ $entity_type }` entities (or their subtype and field definitions) as they are processed, including unpublished ones; for access checks, listings and deletions it also learns whether the visitor is signed in and which `{ $entity_type }` permissions they hold (who they are and their roles only with `visitor:read`); of a listing it sees only the subtypes it is limited to (the visitor's search terms and filters only with `visitor:read`)
        [page] Receives the shared properties of every page (site name, properties added by others; the visitor's menu only with `visitor:read`), never the visitor's account, messages, form errors or form input
        [own] Receives calls addressed to this plugin only
       *[open] Receives a notification that carries no site data
    }{ $effect ->
        [notify] ; it cannot change anything through this hook.
        [entity_veto] ; with `entity:write:{ $entity_type }` it can stop the operation.
        [entity_collect] ; with `entity:write:{ $entity_type }` it can add validation errors or restrictions (and so block the operation).
        [entity_alter] ; with `entity:write:{ $entity_type }` it can change their contents.
        [extend] ; it can add new properties, never change existing ones.
        [veto] ; it can stop the operation.
        [collect] ; it can add to the result.
       *[alter] ; it can change the payload.
    }
