# Changelog

All notable changes to Corlith are written here. The form is that of
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and versions follow
[Semantic Versioning](https://semver.org/). Before 1.0.0, a new minor version may change how
things work; read its entry before you upgrade. Releases are made as
[docs/RELEASING.md](docs/RELEASING.md) describes.

## [Unreleased]

### Added

- More than one model provider. Name them in `[ai.providers]`, a model on your own server among them,
  and say with `ai.site_assistant_provider` and `ai.plugin_assistant_provider` which assistant asks
  which. Each has its own list of the site's data it may be sent, and is sent nothing of the site
  without one. No provider takes the place of another. A site with one provider needs no change.
- `corlith ai qualify --provider NAME` checks a model before an assistant uses it. `corlith agent policy`
  and the page **Agents** show every provider with its list, and `corlith doctor` says when a chosen one
  lacks its key.
- Menu links and content pieces in zones may name content by its stable key (`key:<type>/<key>`), so
  they show the right item after configuration was moved to another site. The key is looked up when
  the page is made, for visitors who may view the item; one that names nothing shows nothing.
- `corlith config export` and the export page name content by its key where it has one. An import
  takes keys and ids.
- The content form shows an item's key and lets whoever holds `content.set_keys` give it a first one.
- `corlith doctor` says which keys in the configuration name nothing you may see (check `keys`).
- An administrator can start the scheduled backup now: *Back up now* on the dashboard, or
  `corlith backup now`. It is the same job with the same settings, one at a time, and audited.
- Each account that decides approval requests can turn off its own mail about new ones.
- The records of scheduled backups are listed on the dashboard and by `corlith backup list`.
- Each administrator can turn off their own mail about a failed backup. If all did, all are mailed.
- Undoing the deletion of a menu, a listing, a presentation, a form or a stage set brings its
  translations back, each if you may translate configuration into its language. The page and
  `corlith log undo` name those that stay out.
- Content files carry an item's translations, the address somebody typed and its review stage. The dry
  run names each. An import refuses what you may not give, such as another item's address or a move
  somebody else must make. Translations into different languages may share an address. Files of an
  older version still import.
- The tool `content.move_stage` moves an item to another review stage with the checks of the form.
  `content.unpublish` takes the name of a move, so that taking down such an item can be asked for too.
- `menu.update` moves a link below another one or to the top level (`parent`, `top`).
- The criteria of a listing may name a term by its key (`key:<term set>/<key>`), and exports do.
- A notice to everybody whose authenticator is removed because the site's two-step key was replaced.
- The filter of the content list by review stage, the refusal of a move, and the choice of a listing for
  the home page or a zone show translated labels where configuration translation has them.
- Each background job has a page (**Jobs**, then its type) and `corlith jobs show <ID>`: its state, queue
  and times, why each failed attempt failed, and what you can do with it. Never its payload.
- Pause and resume a queue of background jobs on every server, on the Jobs page or with
  `corlith jobs pause|resume <QUEUE>`. The queues of mail and of notifications cannot be paused, and in
  the others only what may wait does. `corlith doctor` and `corlith status` say what is paused.
- Everybody who can sign in can confirm their email address and change it (`/account/address`), wherever
  the site sends mail. A new address takes the old one's place when the link mailed to it is used, and not
  before. So an account whose address an administrator changed can get password-reset links again.
- `corlith personal export` and `erase`, and the page **Personal data**, include an address that waits to
  be confirmed.
- Each account can ask for emails about product and security updates, and withdraw that, at
  `/account/address`. The time it asked is stored. Those emails are not sent yet.
- The Page Designer to try without an account: `npm run build:demo` in `frontend/` makes a folder of
  static files with the designer and a page in it. It sends nothing to a server; what a visitor makes
  stays in their browser.

### Changed

- Sign-in, registration and the other account pages load the site theme's token stylesheet and
  stylesheets, and carry the themed look, so they match the rest of the site. Design sheets still
  stay off those pages. The administration still carries no theme.
- The administration's menu is in groups: Content, From your plugins, Structure, Appearance, People,
  Languages and System. Where there is little room (a telephone, a window that is not tall) they are
  folded but for one, and the browser remembers which. *Your card*, *API tokens* and *Sign-in
  security* are now behind your name in the top bar. No address changed.
- For modules in Rust: a `MenuItem` names its group with `group(MenuGroup::…)`. Without one it stands
  with the plugins' pages.
- A conversation with the site assistant does not follow the model to another address: after the
  provider was changed, the next message begins a new conversation, and the page and
  `corlith assist` say so.
- Where an item holds a private file, what it says of that file (description, alternative text,
  title) is told to the assistant's model only if the list of its provider has `personal_data`.
- The state tools no longer turn another account's mail about approval requests on or off.
- The jobs that mail about an account (a changed password, address or two-step sign-in) and the mails
  to administrators no longer keep the address once they are sent.
- The assistant for the site tells its model of your own files only, even if you manage the whole media
  library, and of private files only if the list of its provider has `personal_data`.
- An import of configuration stores menus, path settings and address patterns as their forms do:
  titles cleaned, links in order, no space around a pattern. An import that would leave a site with
  more menus than the form makes (20) is refused.
- Placing a block in a zone needs the right to view that block.
- Pages of the administration load about 25 kB less (compressed): the wording of the Page Designer is
  sent to its own pages alone.
- A key that is not free is refused without saying that a hidden item has it.
- A search whose words the database cannot read finds nothing, and is logged, instead of failing.
  A database that does not answer is still an error.
- Plugins take turns in the queue of background jobs they share: one with many due jobs no longer delays
  the others. `corlith jobs run-due` runs one job of a plugin after every three of Corlith and its
  modules, whatever its priority.
- Hooks fired by background jobs and by the command line are attributed to the system, no longer to
  nobody.
- The last error of a background job names no mail address in any of the usual spellings, encoded ones
  among them.
- The browser side runs on Inertia 3.12.
- A form may send 64 KiB, and the larger ones (content, designs, lists and trees of settings) 2 MiB, those
  only from who is signed in. More is answered on the form, with what was typed still there.
- A sign-up, password reset or change of address that is refused for asking too often, or whose account
  changed before the mail went out, shows as a cancelled job with the reason, not as a finished one.

- Whether somebody who signs up wants emails about updates is asked on the page the mailed link opens, not
  with the address, which anybody can type. A choice made with an address that is not confirmed yet does
  not count.
- One send takes at most a third of `jobs.timeout_secs`, whatever `mail.timeout_secs` says.

### Fixed

- A mail whose job was stopped half way (a restart, a time limit, a server that went away) is tried again,
  instead of the job reading as finished with nothing sent. After three sends of an account mail that may
  have gone out, the job is dead and says so.
- Asking for a password reset, a sign-up or a change of address again after the account changed is carried
  out while the earlier request still waits. Both were dropped.
- Designed parts have their styles on every public page that shows them: a term's page, a listing and an
  error page showed them without.
- An address that does not exist costs less: what its zones hold is prepared once for every address
  that the same placements match, not again for each.
- Somebody who signs up on the way to another page of the site, such as a sign-in another service asked
  for, goes on to it once the address is confirmed. The mailed link carries the page, which is only
  ever one of this site.
- A background job that you cancel while it runs no longer runs again when its attempt fails, its server
  stops or goes away, or a plugin puts it off. `corlith jobs cancel` and the Jobs page no longer say that a
  job had finished when it had just been put back to wait.
- An import of content files no longer stops half way because one of its items got, from the pattern
  of its type, the address that another file gives. The address a file gives comes first; the other
  item gets a number behind its own. When a save does stop an import, the error names the file.
- Whoever approves that an item is taken down is told when a newer version of it is in review, which
  stays there.
- A plugin's page stands in the administration's menu with the plugin's id beside its name, unless the
  name says just that, so no plugin passes for another or for a page of Corlith. A name that differs from the id by more than letter
  case and spaces for underscores, or that another plugin's id could be read as, has the id beside it.
- An item whose address has a number behind it no longer gets a redirect from that address to itself
  at each save.
- In French, the pages of a used or expired link (sign-up, password reset, one-time sign-in) say that the
  link cannot be used and where to get another, instead of showing the form again.
- On a narrow screen the links of a signed-in person at the top of the site go onto a second line instead of
  past the edge.
- The error kept of a failed mail about an account no longer shows an address that the mail server
  repeated in other letter case.
- A request for a backup that the job queue refused, or that another came before, is no longer
  recorded as a backup that was started.
- Deleting an account, or erasing a person's data, also deletes how they set up the Page Designer.
- The key of a model provider is not shown when the settings are printed for debugging, when a key is
  written like a number, or when a model server repeats it as its reason for ending an answer.
- Renaming a content type, a term set or a type of block kept its items' keys under the old name, so
  nothing found them any more. The keys now move with it.
- The list of scheduled changes fits a telephone.
- The button that opens the calendar of a date field shows that it has the keyboard's focus.
- Whoever signs up, asks for a password reset or changes their address while the mail server is away gets
  one mail with a link that works once it is back, if that is within three hours. Until now nothing was
  sent after a few minutes, and each try counted against the limit of requests an hour.

## [0.2.0] - 2026-12-24

The first published release. If your site runs the unreleased 0.1.0 of December 2026, read "Before you
upgrade".

### Before you upgrade

- Make a backup of the database and of `storage`. There is no downgrade: that backup, with the
  version that made it, is the way back.
- Stop every server and worker of the older version before the new one starts. Database migrations
  run by themselves.
- Give a server 90 seconds to stop. In a Compose file of your own, add `stop_grace_period: 90s`.
- Move pages, redirects and listings of your own that have the address `/sign-in-link` or
  `/design-styles`, or one that begins with `/account`: these belong to Corlith now.
- Upgrade Corlith before its plugins. Plugins at 1.0.1 show times on the site's clock; set it under
  *Site time zone*.

### Added

- One program, `corlith`, with SQLite built in; PostgreSQL, MySQL and MariaDB are supported too.
- Setup of a new site in the browser or from a script, with `corlith setup`.
- Content types and fields defined in the browser, revisions on every save, translations, and
  configuration that can be exported and imported. Articles and pages of a new site hold formatted
  text; a site that exists keeps its fields.
- The Page Designer: design a page on the page itself, with ready-made pages and sections, a look of
  its own for phones, and shared styles. `corlith design check` lists pages that show something gone.
- Users, roles and permissions, two-step sign-in, sign-up and password reset, and an audit log.
- Undo from the audit log for many changes, and an inbox in which an API token or an agent asks a
  person before something is removed. The inbox is off until an administrator turns it on.
- Agents with an owner, tokens and budgets of their own, which can be paused.
- Plugins as signed WebAssembly components in a sandbox, with the capabilities an administrator
  grants them, and a catalogue of published ones.
- For plugins: closing parts of the site, short links, own pages in the sitemap, public files, and
  events for missing pages, searches and followed links. The interface is still 0.3; a plugin that
  uses these needs Corlith 0.2.0.
- A page `/account`, which lists what plugins offer a signed-in person.
- Themes as signed packages, with zones for pieces of a page.
- Addresses, redirects and menus, categories, search, a sitemap, caching, background jobs, mail
  and media.
- A slogan and an icon for the site, and films of YouTube and Vimeo that play on the page if you
  allow it.
- A web API with scoped tokens, and an assistant that drafts plugins with a model you choose.
- An assistant for the site itself: say what you want, read the plan, carry it out. It is off until
  you turn it on. One person can use 500,000 tokens a day, which a setting changes, and the admin's
  menu shows it only while it is on.
- Backups on a schedule, into a directory or a bucket. The dashboard, `corlith status` and `corlith
  doctor` say when they are not encrypted.
- Requests that a person decides, and mail to those who may decide them. The mail is on by itself
  (`approvals.notices`), but requests are off on a new site, so nobody is mailed before you turn
  them on.
- Preview environments, a first version on the command line: `corlith preview` copies a site, without
  personal data unless asked, shows what changed on either side and brings chosen changes over.
- A command line for operators, encrypted backup and restore, deploys and maintenance mode,
  copying between environments, and an importer for WordPress export files.
- The administration, the account pages and the default theme are held to WCAG 2.2 AA by browser
  tests in English and French, light and dark, down to 320 pixels; what a page and a request may
  cost is held to a budget; what a site keeps about a person is accounted for table by table.

### Changed

- Visitors whose browser asks not to be tracked are no longer counted.
- A plugin's form that asks for a password, a PIN or card details is left out, and the rest of the
  page stays. The help and example text of a field are looked at too.
- Links to the site itself no longer carry `nofollow`, except in visitors' comments.
- When two windows edit one page, the first to save keeps its draft and the other one says so.
- Smaller versions of public pictures that are missing are made in the background.
- When the address of an account changes, the old address is told.

### Fixed

- An approval in the inbox runs exactly what its page showed, or nothing.
- Imports keep the joiners that Persian, Indic scripts and emoji need.
- An SVG with an attribute name outside ASCII no longer stops its upload with an internal error.
- A page with a countdown is no longer kept past the moment the countdown ends.
- What the audit log says of a page that was published, taken down or deleted no longer comes up to
  a minute late.

### Known issues

- When very many items are changed at once, a plugin can miss a few of them. The log says so.
- Several parts still await independent security review; [docs/ROADMAP.md](docs/ROADMAP.md) says
  which.
