# Design: Browse plugins

Status: approved on 2026-12-22 with the decisions in section 9. Sections 2 and 3 were reviewed
(an independent review) and section 2 was made simpler after it; the
reviewer looks at that again.

An administrator opens Plugins > Browse, finds a plugin, presses Install, reads what it asks for and enables it. Browse is another way to
bring the file: every check of an uploaded package stays, in the same function (`governance::plugins::install`).

## 1. The catalogue

One file, `https://corlith.org/downloads/plugins/index.json`, that any web server can serve. Packages and pictures lie beside it.

```json
{ "format": 1,
  "catalogue": "<the catalogue itself, as JSON text>",
  "signatures": [{ "key": "<hex>", "signature": "<hex>" }],
  "charter": { "number": 0, "keys": ["<hex>"], "by": "<the reserve, hex>", "signature": "<hex>" } }
```

The signature is inside the file, so a fetch never meets a new index with an old signature. It covers `corlith-plugin-catalogue-v1\0` and
the exact bytes of the text, so nothing has to be brought into a canonical form.

- **Catalogue:** name, `charter` (the number of the statement its signer works under), `sequence`, `issued_at`, withdrawn publisher keys with the
  reason, other publishers (section 8), plugins.
- **Plugin:** id, name, one line, categories, keywords, licence, author, page address, emblem (inside, at most 8 KiB), up to four pictures
  (path, size, SHA-256, alternative text), and texts: about, what it does in groups, can, cannot, not yet.
- **Version:** file path, size, SHA-256, publisher key, plugin interface, Corlith versions (a range), other plugins needed, date, what is
  new, capabilities, security update or not, withdrawn with the reason.

Paths are relative and stay **below the folder of `index.json`**: names of letters, digits, `.`, `_`, `-` and `+`, none beginning with a
dot. Another server, another folder of the same server, `..`, an encoded slash and a query cannot be written. This matters because the rest
of that server may be a site with other people's content and uploads, as corlith.org is. (A plugin's page address is only a link for the
administrator's browser; the site never fetches it.) Bounds: 4 MiB for the file, 2,000
plugins, 50 versions each, 300 KiB for a picture (PNG, JPEG or WebP; never SVG), 32 MiB for a package.

`corlith plugin catalogue build <FOLDER> --out <DIR> --key <FILE>` makes it from packages and the page texts in `plugins/<id>/page/`. Id,
version, capabilities, digests and publisher are read from the package, never typed. `sequence` is the time of issue in seconds and always
more than the last one, so it cannot be lost. `catalogue renew` changes only number and date. No command makes a new list from one that the
given keys did not sign, and `build` says what changed since the last. `catalogue check` reads one as
a site would and says how many days are left before sites show the warning.

Settings, `[plugins.catalogue]`: `enabled` (true), `address` (corlith.org), `keys` (empty: the built-in ones), `daily_look` (true: may be
asked for). Another address without `keys` is refused at start. The address may also be a **folder on the server**: for closed networks and
for trying things out, so the network guards need no exception for inner addresses.

## 2. Keys

Three keys, each with one power:

- The **publisher key** signs packages. It has no say over the list.
- The **working key** signs lists. It can never make a package acceptable, and has no say over keys, its own included.
- The **reserve**, kept elsewhere, signs no list. It says in one numbered statement, the *charter*, which working keys count
  from now on. A key it does not name counts no more. The highest number wins, in any order of arrival.

Built in: `corlith-core/src/official.rs`, `CATALOGUE_KEYS`, `CATALOGUE_RESERVE` and `PUBLISHER_KEYS`, **all empty now**. A build
with `CORLITH_RELEASE=1` does not compile while one is empty, no key, or there twice; `cargo xtask release-keys` checks the same.
A build without them says so at every start and on Browse, and asks nobody. The publisher key counts like an entry in
`plugins.trusted_keys`; `plugins.trust_official_publisher = false` removes it.

**Every list names its charter** inside what is signed, and lists are compared by that number first and their own second. So a new
charter begins a new count: a thief's high numbers do not stand in the way, and no list from before the change is taken again. A site
keeps the newest charter, also from a file it refuses. **After a theft** the owner signs one charter with the reserve that names a new
key. **A planned change** is the same act: first a charter with both keys, later one with the new key alone.

**Why not handovers.** The first version let a working key name its successor, gave keys ranks and had withdrawals. The review found that
a successor of the reserve could end the reserve (BD1) and that a thief could spoil the replacement key by naming it first (BD2). Both
could be patched with further rules. But whatever a working key may say about keys, a thief may say too, and first. Now it can say
nothing, so there is nothing to weigh against the reserve. The price: a planned change needs the reserve taken out, too. That happens every
few years, and whoever has done it once can do it after a theft.

**If the reserve is lost,** nothing changes until the working key has to; then a Corlith release brings new ones. **If the reserve is
stolen,** only a release helps. A release that brings new keys also takes over the charter's number.

**Changing the publisher key** needs nothing new. A Corlith release carries both keys side by side; installed plugins follow by the
existing `plugin.rotation`. A publisher key that the list names as withdrawn is no longer offered. Running plugins are not stopped: a
stolen working key must not be able to switch off plugins everywhere.

## 3. Threats and answers

| Attack | Answer |
| --- | --- |
| Another file in place of a package | Size and SHA-256 from the signed catalogue, before the package is opened; then its own signature, as today |
| Another plugin under a known name | Id, version, publisher and capabilities must equal the entry; the pinned publisher stays pinned |
| An older version with a known hole | Only the newest fitting version that is not withdrawn is offered; the plugin manager already refuses to go below an installed one |
| An older catalogue | (charter, `sequence`) never goes down; the same numbers with other contents are refused |
| Holding the catalogue still | Its date is always shown; after 60 days a plain warning. No expiry: it would stop installing when we are late |
| Reaching other places | Paths only below the list's own folder; one origin, `https`, port 443, public addresses only, connected to as checked (`plugin_outside::ask`), no redirects, bounded size and time |
| Markup or scripts in texts or pictures | Plain text, bounded, without control or direction characters; pictures come through the host, checked by digest and type, `nosniff` |
| Changing the copy in the database | The signed file is kept and checked whenever it is read, and the newest numbers stand a second time in the plugin directory, as the ledger's head does |
| A server without a key sends rubbish | What was read is written anew and tried before it replaces the last good list |
| A stolen working key | No package without the publisher's signature. But until the reserve speaks it can hide plugins, describe them badly, and **offer an older version with a known hole to a site that does not have the plugin**. A version once named as withdrawn stays so on every site that saw it, until the charter changes. Reasons are shown as quotations with whose they are, and never with advice to revoke a key |
| A stolen publisher key | As today: review, release age, revocation; and the catalogue has to list the file too |

What remains: a site that has never seen the new charter believes the stolen key for as long as somebody keeps the charter from it, and a
new site cannot know which versions were withdrawn if the list hides it. Somebody who can write the plugin directory as well as the database
can bring back an older list; they could change the plugins themselves.

## 4. What is told to whom

- Before an administrator presses "Show the plugins" the first time, nothing is asked. It says there: *"Your server will fetch
  the list of plugins from corlith.org. The list is the same for everyone and nothing about your site is sent, but corlith.org sees your
  server's address, and when you open or install a plugin, which one it is."*
- Always the whole file, with the user agent `Corlith`: no version, no cookie, no `ETag` sent back (it could be used as an identifier).
- **Two limits to the promise.** Any server sees the address a request comes from. And fetching a package or a picture shows that *this
  address* wanted *that plugin*. The page says so before the first look and beside Install.
- The daily look is asked once ("Look for updates once a day?") and is off until answered. `enabled = false` switches off everything,
  `daily_look = false` the question and the look.

## 5. Screens

1. **Browse** (`/admin/browse-plugins`): search, categories, sorting (name, newest, updated); cards with emblem, name, one line and state
   (Installed, Update, Needs a newer Corlith); 24 a page. Searching happens on this server. Its date and "Look again" at the foot.
2. **A plugin** (`/admin/browse-plugins/{id}`): what it does, pictures, what it asks for, cannot, not yet, versions, whether it works here
   and why not. Plugins it needs, or works better with, are named before Install, with a link to each; none is installed unasked. Install asks for the password as an upload does, then opens the existing consent screen (`/admin/plugins?review={id}`).
3. **Updates**: one line on Plugins and on the dashboard for whoever may administer plugins: "2 updates, 1 of them for security". An
   installed version that was withdrawn is named with its reason. Update fetches; the site's upgrade policy and release age then decide, and
   the line says "waits until <time>, or approve now". A first install never waits: the release age is for upgrades only.
4. **States**: not yet opened, no connection (the kept list stays usable), old list, refused list (why, and that the last good one is
   shown), switched off, nothing found, uninstalled again, and installed but no longer in the catalogue (it keeps running; nobody offers
   updates for it here).

## 6. Command line

`corlith plugin search [WORDS]`, `install <ID>` (a file when it names one: it ends in `.tar.gz` or contains `/`), `outdated`, `update <ID>`.
They use the kept list; `--look` fetches it anew. The first use needs `--look`, which prints the sentence of section 4.

## 7. The ledger's key

In production no plugin is installed without a key for the publisher ledger, so Install would have failed on a site whose owner never
opened the settings. A new site therefore makes the key itself, at its first start, in the file `.ledger-key` of the plugin directory; a
setting goes before it.

- **What the file adds.** Whoever can write to the database alone (through a hole in a query, with its password, by putting back a changed
  copy) cannot forge a pin or an exemption. That holds also when an SQLite database lies in the same folder: the two are different files.
- **What it does not add.** Anything against somebody who can write the site's files. They could replace the key, and the plugins with it. A
  copy of the whole folder also has both. Whoever wants more keeps the key in the settings, elsewhere.
- **When it is made.** Only while there is no ledger entry, no plugin and no exported head, since a key made later would vouch for what
  somebody may have written before; and only where the plugin directory plainly lasts. Elsewhere Browse says what to set.
- **When it is lost or damaged.** It is never replaced silently. Before, production did not start and elsewhere the ledger counted as one
  without a key. Now the site starts, all plugins are held with their restrictions denying, and nothing is recorded, so that putting the
  file back is enough. A new key is made by hand only; it vouches for nothing the old one had vouched for, so the plugins stay held until
  `plugin ledger-adopt` has a decision on every entry.

## 8. Later: plugins of other publishers

corlith.org is to list plugins of other developers one day. Nothing of that is offered in the first release, but its sites must be able to
read such a list. So the list may already name **publishers**: a name, their keys, a page, whether the directory has checked who they are, and
the plugin ids each may publish. An id belongs to one publisher, and the list is refused when a plugin is signed by another, or when a
name reads as Corlith's, as the list's own or as an official one, look-alike letters included. A site of the
first release shows such a plugin as "by Ada, not by Corlith", says why it is not offered, and takes the rest of the list as always. Fields
it does not know are passed over; whatever is no plugin gets a field of its own beside `plugins`.

How it would work then:

1. The plugin's page shows who publishes it, that the directory has checked them (or not), and that this is not Corlith.
2. Install fetches the file and checks it against the list, as today. The package is then *staged*, not refused: its signature is valid, by a
   key this site does not trust.
3. The consent screen asks one question more, before the permissions: "Do you trust Ada with this plugin?", with the key's fingerprint, and
   the administrator's password.
4. Only that yes makes the key count, **pinned to this one plugin id** in the publisher ledger (the ledger already pins a key for each id),
   never for all ids as `trusted_keys` does. Another plugin by Ada asks again.
5. From then on it is an installed plugin like any other: updates by the pinned key follow the site's policy, another key needs a review, and
   revoking the key stops it.

What does not change: **the list presents, it never vouches.** It cannot make a package acceptable, not even one of a checked publisher; a
stolen working key could present a false Ada, and would still need an administrator's yes for each plugin, on each site. `checked` is
therefore shown as the directory's word, not as Corlith's.

## 9. Decisions

1. A working key and a reserve kept elsewhere are built in from the start.
2. The built-in publisher key counts for every plugin id. The Plugins page shows which keys are trusted, that this one came with Corlith and
   how to remove it. An id pinned to another publisher stays so. The release notes say that upgrading adds a trusted key.
3. A plugin's pictures are fetched when its page is opened, and the first sentence says so.
4. Security updates wait out the release age like others; one press approves them. The catalogue key is no registry key.
5. The warning comes after 60 days.
