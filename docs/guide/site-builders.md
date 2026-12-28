# Site builders guide

This guide is for the person who builds and looks after a site in the Corlith admin: you sign
in, set up people and roles, define content types, write content, move configuration between
sites, and install plugins.

> **Status: pre-release.** The admin described here is what exists today. Several things you
> may expect are not built yet, among them a block-based editor, scheduled publishing, media
> uploads, menus, themes, translations and workflow states. [docs/ROADMAP.md](../ROADMAP.md)
> lists what is planned.

Other guides: [self-hosting](self-hosting.md) (settings, mail and servers),
[command line](command-line.md), [agents](agents.md). The index is [README.md](README.md).

## Sign in

Open `/login` on your site. Enter your **username or email address** and your password.

- Every failure shows the same message, whether the account is unknown, blocked or the
  password is wrong. This is on purpose.
- After several failed attempts you are asked to wait. The wait applies to the account and to
  your network address, and is the same for accounts that do not exist.
- The first administrator is made by whoever runs the server, with the command
  `corlith user create` (see the [command line guide](command-line.md#people-and-roles)).

The admin is at `/admin`. The menu on the left shows only what your roles allow. If a section
is missing, you do not hold its permission.

If your site has password reset turned on (it is on by default, and works when the server can
send mail), the login page has a **Forgot your password?** link. If sign-up is open, it has a
**Create an account** link. See [Sign-up and password reset](#sign-up-and-password-reset).

### Find your way

The menu of the administration is in groups: **Content**, **From your plugins**, **Structure**,
**Appearance**, **People**, **Languages** and **System**. You see the groups in which there is a page
you may open. In a small window, or on a telephone, one group is open at a time: the one of the page
you are on, or the one you opened last. Your browser remembers it; the site is not told.

What is your own is behind your name, at the top: **Your card**, **API tokens** and **Sign-in
security**.

## Confirm with your password

For some changes, Corlith asks you to enter your current password again before it acts. This is
called step-up confirmation. It means a stolen session, or a screen left open, cannot make the
most sensitive changes alone.

You are asked for your password to:

- apply a configuration import,
- enable a plugin, approve a staged plugin update, or change a plugin's settings that could
  lift its restrictions,
- disable or uninstall a plugin that restricts access, and recover a held plugin,
- revoke a publisher key.

A wrong password is refused. After five wrong confirmations within 15 minutes, further
attempts are refused until the oldest one is more than 15 minutes old. Failed confirmations
are counted separately from sign-in failures, and only for you.

**Confirm it is you.** Adding or changing people (their roles, address, password or status),
changing roles or permissions and making an API token also need a recent confirmation: when you
make such a change, a **Confirm it is you** dialog asks for your password and, if you use
two-step sign-in, a code from your app. For the next ten minutes your session may make these
changes; make the change again after confirming. If you use two-step sign-in, the changes
above that ask for your password also need this confirmation (for the code).

## People, roles and permissions

### People

**People** (`/admin/people`, needs `user.view`) lists accounts with their status (`active`,
`blocked` or `pending`), roles and last sign-in. Search by name or address.

To add someone, choose to create a person and give a username, email address, status,
roles and a password. The password must be at least 12 characters.

Changing a person's email address, status, roles or password ends all of their sessions, so they
have to sign in again. A changed address also has to be confirmed again, and if the old one was
confirmed, a mail there says that it was changed, also when the account is blocked. Writing the same
address with other capital letters changes none of this.

The new address is used at once, but not confirmed: a link to choose a new password is not sent there
until the person confirms it. They do so themselves, on their page [Your email
address](#your-own-email-address).

You cannot block or delete your own account, and you cannot remove your own administrator
access. The site never goes from having an active administrator to having none.

### Roles

A role is a named set of permissions. **Roles** (`/admin/people/roles`, needs `role.administer`)
lists them.

- `anonymous` is what every visitor who is not signed in holds.
- `authenticated` is what every signed-in person holds.
- `administrator` holds every permission. Built-in roles cannot be deleted.
- You can create your own roles, for example `editor`. A role has a key, a label and
  a position that orders the lists. Only administrators can mark a role as an administrator role.

### Two-step sign-in

Two-step sign-in asks for a code from an authenticator app (any app for time-based one-time
codes, RFC 6238) after the password. Without the code the password alone signs nobody in.

- **Set it up** on **Sign-in security**: under **Your account** on the site (`/account/security`), for
  everybody with an account, and behind your name at the top of the administration. Enter your password, scan
  the QR code with the app (or type the key shown beside it), and enter the code the app shows
  with your password again. The QR code and key are shown **once**, on the page that answers
  your password: if you reload, the page asks only for the code (if the app already has the
  key) or lets you start again. You then get ten **recovery codes**, shown once: keep them
  somewhere safe. Each works once, instead of an app code, if you lose your phone.
- **Changes need the second factor too**: replacing the authenticator, making new recovery
  codes, removing it and making an API token ask for your password **and** a code from the app
  (or a recovery code). A stolen session with the password alone cannot change them.
- **Signing in** then takes two steps: the password, then a code from the app or a recovery
  code. The second step has to follow within ten minutes, in the same browser. Wrong codes are
  limited like wrong passwords (five per account per 15 minutes, and per address and network),
  and a code once used is never accepted again. Each wrong code is recorded in the audit log;
  after three in a day the account is told by mail (someone may know the password), and after
  ten in a day app codes are no longer accepted until the next day — only a recovery code signs
  in. Change your password if you get that mail.
- **Require it for a role**: tick **Require two-step sign-in** on the role's form. Members
  without an authenticator are signed out at once. At their next sign-in they first enter an
  **enrolment code** — mailed to their confirmed address by that sign-in, or, on a site that
  sends no mail or for an account without a confirmed address, handed to them by an administrator
  (below) or the operator (`corlith user two-step-enrolment-code <USERNAME>`) — and only then set up
  the app. A mailed code works for 15 minutes; signing in again meanwhile sends no other one. Someone
  who only knows the password cannot set up an authenticator of their own. **Before you mark
  a role, make sure its members (administrators above all) can receive mail or ask the
  operator for a code, or have them set up an authenticator first.** Tick it on
  `authenticated` to require it of everyone who signs in. Only administrators change it on a
  role an administrator holds, `authenticated` included. While a role requires it, a member can
  replace their authenticator but not remove it.
- **Hand somebody an enrolment code**: on the person's edit page press **Make an enrolment code**
  and enter your own password, and your own code if you use two-step sign-in. The code is shown
  **once**. It works once, for 24 hours, together with the person's password: make sure that you
  give it to the right person. It takes the same permission as a reset (next point), and only for
  accounts whose roles you could assign. The owner is told by mail that a code was made.
- **Locked out?** Someone holding the restricted permission **Reset another account's two-step
  sign-in** (`user.two_step.reset`), or an administrator, can reset it on the person's edit page
  (with their own password again, and their own code if they use two-step sign-in), for
  accounts whose roles they could assign. The person then signs in with the password alone, or
  sets up a new authenticator (with an enrolment code) if a role requires one. On a self-hosted
  site the operator can also run `corlith user two-step-reset <USERNAME>`.
- Setting up, replacing, making new codes, removing, resetting and using a recovery code are
  recorded in the audit log and mailed to the account's confirmed address, and end the
  account's other sessions and its API tokens (like a new password). A password reset by mail
  does **not** remove the second step.
- **In the browser** every page you are shown while you are signed in, of the administration and
  of the site itself (the preview of unsaved work and unpublished items included), and those that
  show a key or recovery codes at sign-in, are kept encrypted in the browser's history, whose key is
  replaced when you sign in or out: after signing out, going back asks the server before it shows
  any of them, in that tab or in any other tab of the same browser (this needs a secure page,
  `https:` or `localhost`). Without a connection you see a message instead of the page. In a
  page you left, what you typed and did not send is not shown to the next person who signs in. A browser that
  keeps such pages against the site's instruction may show the old one for an instant first; none
  is known to.
  A private window or another browser profile is signed in, and out, on its own. In a browser set to
  refuse storage to the site, a tab that was asleep when you signed out may miss it, and links within
  the administration do not work: load each page by its address. A page that was
  just being opened in another tab when you signed out may be shown again there.
  A page that is on the screen in another tab stays there, with what you typed, and when your
  session only runs out nothing is forgotten: on a shared computer, sign out and close every tab.
- **API tokens** do not take a second step: a token is made from a signed-in session with the
  password again (and a code, when you use two-step sign-in), and stops when two-step sign-in
  changes.

Passkeys and single sign-on are not available yet.

### Permissions

**Permissions** (`/admin/people/permissions`) is one grid: a row for each permission and a
column for each role. Tick a box to grant it.

Every built-in feature and plugin declares its own permissions. Each content type adds
`<type>.view_published` and `<type>.view_unpublished`, and each subtype (see
[Content types](#content-types-and-fields)) adds permissions to create, edit own, edit any, delete
own and delete any.

Some permissions are marked **restricted**, because they reach far. These are: administer users,
administer roles, reset another account's two-step sign-in, administer content structure, administer site configuration, use the assistant,
administer plugins, administer jobs, administer the cache, administer mail and view the audit
log. Restricted permissions are never granted to `anonymous`. Granting one to `authenticated`
(everybody who signs in) needs an explicit confirmation.

Operators can read and change a role's grants from the command line too, through the same rules:
`corlith role permissions editor`, `corlith role grant editor --permission
content.view_unpublished` and `corlith role revoke editor --permission user.view` (see the
[command-line guide](command-line.md#corlith-role)). A site built from files grants its roles
this way after `corlith config import`.

### Who can change what

You can only hand out authority you hold yourself. A person who is not an administrator is
limited like this:

- They can grant or revoke only permissions they hold, and never restricted ones.
- They can create roles (which start empty), and change or delete only roles whose permissions
  they all hold.
- They can change another account (its username, address, password, status) only if every role
  that account holds is one they could assign themselves. They cannot touch an administrator's
  account.
- They cannot assign or remove administrator roles.

Administrators are not limited this way. The command-line operator also has full authority.
The rules are enforced in one place, and every change is recorded in the [audit log](#the-audit-log).

### Account cards

An **account card** is what an account says about itself: a display name and the fields your
site gives cards (a new site has a biography, a portrait and links). Add, change or remove card
fields under **Structure → Account card** like any content type's fields; arrange how cards are
shown (presentations `full`, for the card page, and `summary`) and edited (entry forms) there
too. A card never holds sign-in details: fields cannot be named after them (`email`,
`username`, `roles`, `status`, …), and nothing copies an account's username, address, password
or roles into a card.

- **Your card**: everyone who may change their own card (`cards.edit_own`, given to every
  signed-in account) edits it at `/admin/account/card` — this page needs no admin access. A
  portrait can be uploaded there by accounts whose role holds `media.upload`, also without admin
  access; a file uploaded there is stored without its name (as `file.png`, for example). The
  display name is one line without hidden characters; joiners, variation selectors and emoji
  sequences are fine where the writing needs them, marks that change the direction of text are
  not.
- **Someone's card**: from a person's edit page, **Account card**. Changing someone else's card
  needs `user.administer`, follows the same rule as other changes to people (you cannot change
  the card of an account whose roles you could not assign, nor an administrator's), asks you to
  confirm with your password first, and is recorded in the audit log (`user.card`).
- **Nothing is public by default.** Under **People → Account cards** (`cards.administer`,
  restricted) choose:
  - *Public card pages*: none (the default); accounts with published content; or accounts that
    turn theirs on (a "Show this card publicly" box appears on the card form). A blocked or
    unconfirmed account's card is never public, and deleting an account deletes its card.
  - *Who sees each field*: the account and people administrators (the default), also everyone
    who may see the people list, or everyone the card is public to. People who may see the
    people list find each account's card there, in the **Card** column.
  - *Bylines*: name the authors of items on public pages by their public card's display name,
    linked to its page. Without bylines public pages name no author. Usernames are never shown
    on public pages or to API callers who cannot see the people list.
    A plugin that closes a card to visitors closes its page and its picture, not the name under
    the author's open items: that name is public.
- **Pictures of a card** are seen by exactly those who may see their field, and no longer: when
  the card is turned off, the field is made narrower, or the account is blocked, every address of
  the picture stops answering them at once, and no cache is asked to keep it. The same goes for a
  picture that is replaced or removed and for a deleted account, with one exception: an address
  of a smaller version that the media library or the web API gave the uploader while no card
  showed the picture answers anyone for up to an hour after it was given.
  Its uploader (while its role holds `media.upload`) and people with `media.administer` still see
  the picture at its address, and in the media library if they may open the admin area. If a
  published item shows the same picture, it is seen there whatever the card says.
  Whoever sees a file only through a card is told neither the name it was uploaded under nor when
  it was uploaded; a card names it `file.png`, `file.pdf` and so on.
  **Portraits uploaded before this was so** are public files: anyone with the address can open
  them, and is told the name they were uploaded under and when. The card form says when a card has one. Remove it, upload it again and save. The old file
  stays at its address while an earlier version of the card names it (see below), unless its
  uploader or someone with `media.administer` deletes it from the media library, which needs no
  waiting; caches may keep it for some minutes more.
- **Older display names.** A name saved before hidden characters were refused stays as it is, on a
  card that is on as well, until the card is saved again; the form then says what is wrong
  with it.
- **Earlier versions.** The last four versions of a card before the current one are kept. No page
  shows them, but they are in the database and its backups. What an account takes out of its card
  is gone from the site's database after four more saves, or when the account is deleted.
- Card pages are at `/cards/<card id>`; they are not listed anywhere (no sitemap, feed,
  search or listing), and an address that is not a public card answers "not found" like any
  unknown address.
- **Cards in other languages.** On a site with several languages, a saved card's form shows a
  language switcher: in another language it edits the card's translation there — its display
  name and the card fields you ticked **"Translated per language"** (every other field is the
  card's in every language). The account edits its own; someone else changes a translation
  under the same rules as the card (confirmation, audit), but may not rename it. A card page
  and a byline show the card in the page's language (or its fallbacks) where it has a
  translation — exactly as far as the card itself is shown: the same public state, the same
  "who sees each field" and what the account agreed to, in every language. Translations are
  removed from the same form, and deleting the account deletes them with the card.

## Content types and fields

Corlith models content as typed items.

- An **entity type** is a family of content, such as `content`.
- A **subtype** is a kind within it, such as an `article` or a `page`. Each subtype has its own
  fields and its own permissions.
- A **field** has a key, a label, a description, a field type, whether it is required,
  and how many values it may hold.

**Structure** (`/admin/structure`, needs `structure.administer`) lists entity types and their
subtypes. You can create a subtype, edit its fields, rename it and delete it.

Field types:

| Type | Holds |
|---|---|
| `text` | A short line of text (with a maximum length setting). |
| `long_text` | A longer block of text. |
| `formatted_text` | Text with markup, written in a [text format](#text-formats) (an `allowed_formats` setting limits which). |
| `integer` | A whole number. |
| `decimal` | A decimal number. |
| `boolean` | Yes or no. |
| `datetime` | A date and time. |
| `email` | An email address. |
| `url` | A web address. |
| `list` | One value from a list of allowed values. |
| `entity_reference` | A link to other content, chosen with a search picker. |
| `json` | Structured data. |
| `file` | An uploaded file, with an optional description (settings: `allowed_types`, `max_size`). |
| `image` | An uploaded image with its alternative text, required unless the field's `alt_required` setting is off (settings: `allowed_types`, `max_size`, `max_width`, `max_height`). |

Plugins can add field types.

Things to know:

- Cardinality sets how many values a field may hold: one, or a number, or unlimited.
- A reference field says what happens to the referring item when the target is deleted:
  `restrict` (the default: refuse to delete while something refers to it), `set_null` (save the
  referrers without the reference) or `cascade` (delete the referrers too).
- **Renaming a subtype** moves its content, its permissions and every role's grants with it, in
  one step. Renaming or deleting a subtype is refused while an enabled or held plugin subscribes
  to it by name. The message names the plugins. Disabled plugins only produce a warning.
- **Deleting a subtype** is refused while it still has content. When it succeeds, its permissions
  are removed and every role's grants of them are revoked. Removing a field deletes the values
  stored in it. Think before you do either.
- Subtypes and fields are stored as configuration. You can move them between sites with
  [export and import](#configuration-export-and-import).

## Content

**Content** (`/admin/content/content`) lists items you may see. Filter by subtype and status
(published or not), or search by title.

To create an item, pick a subtype, fill in the title and fields, and choose whether it is
**published**. Only published items are shown to visitors who hold `<type>.view_published`.

- **Revisions.** Every save makes a revision. The **Revisions** page shows who saved what and
  when, and lets you revert to an earlier one.
- **Edit conflicts.** If someone else saved while you were editing, your save is refused with
  "This content was changed by someone else after you opened it." Reload and apply your changes
  again.
- **References.** Deleting an item that others refer to with `restrict` is refused, and a page
  shows what refers to it. Referrers you may not view are only counted.
- **What you can see and do** depends on your permissions: view published or unpublished,
  and create, edit and delete for each subtype (your own, or anyone's). Lists show, and count,
  only what you may view.

The public site shows a front page (a list, or [what you choose](#the-home-page)), and a page for
each item at `/content/<id>`. For visitors who are not signed in these pages are cached for a short time. The
**Caches** page (`/admin/caches`, needs `cache.administer`) shows how the cache is doing and
clears it.

Every public page offers visitors who are not signed in a **Log in** link. On a site without
visitor accounts, clear **Show “Log in” to visitors** on the **Configuration** page
(`/admin/config`; the `visitor_account_links` member of `system.site`, on unless set to
`false`). The link is then left out of the pages altogether. This only hides the link: `/login`
keeps working, so note the address for the people who look after the site. Signed-in people
still see their account links and **Log out**. The change applies to the next page served,
cached pages included.

**The home page.** `/` lists published items, newest first, unless you choose one item or a listing
under **Home page** ("The home page" below; `home_page` in `system.site`). In a configuration file
the value is `""` for the list, `item:<id>`, `key:<type>/<key>` (which travels between sites) or
`listing:<name>`.

## How items are shown and edited

Each content type has **presentations** (how its items are shown) and **entry forms** (how
they are edited). Open them from **Structure**: the **Display of …** link beside a content type
(`/admin/structure/<type>/<subtype>/display`). You need `structure.administer`.

- **Presentations.** `full` is an item's own page, `summary` is how it appears in listings (the
  front page, term pages). You can add more, for example a "card". For each field choose
  whether it is shown, in what order, **how** (its presenter: plain text, shortened text,
  formatted text, a number with decimals, a date, a link, the title of a referenced item, an
  image in one of the site's image renditions, …), where its **label** goes (above, beside, for
  screen readers only, or not at all), and which **section** groups it. A presenter's settings
  and an input's are fields under **Settings of …**, each with what it takes; one that says
  nothing about its settings is given them as JSON. A setting left empty, or at what it is
  anyway, is not stored. Settings are data only: no presenter takes a template or markup. A page sends only the fields its presentation shows, but **hiding a
  field in a presentation is not access control**: the field is still readable through the web
  API and other presentations by anyone who may see it. To keep a field from some people, use
  field access (a built-in feature's or a plugin's `view_fields` rule), which every page, form, listing and
  API answer follows.
- **The line under the title.** *Show type, author and date* decides whether an item's own page
  says them.
- **On a new site** the main text ("Body") of articles and basic pages has no label on their own
  page, and basic pages do not say type, author and date. To change either, open **Structure**,
  **Display of …**, the presentation `full`: the text's **Label**, and *Show type, author and
  date*. **Reset** there shows both. A site made before this keeps what it shows until you change it.
- **Entry forms.** `default` is the form editors get. You can add others (a short "quick" form);
  editors switch between them at the top of the content form. For each field choose whether it
  is offered, in what order, with which input (a text line, a text area, a drop-down list or
  radio buttons, a term picker, …), help text and a section. A form can make a field
  **required** that the content type does not require. It can never do the opposite: a
  required field cannot be hidden, and the form cannot make it optional. A field a form does
  not offer keeps its value when the item is saved through that form.
- **New fields** added to a content type later are shown and offered with their defaults until
  you place or hide them.
- Every change is recorded in the audit log (`display.`) and moved between sites with
  [export and import](#configuration-export-and-import) (`presentation.*`, `entry_form.*`). An
  import with an unknown presenter, invalid settings, a field the content type does not have or
  a hidden required field is refused as a whole.
- **Reset** puts a built-in presentation or form back to its default; a custom one is deleted.
- The admin shows an item as a presentation shows it: open it from the content list, or
  **View** on its edit form, and switch presentations at the top.

What a visitor sees also depends on **field access**: a built-in feature or a plugin may hide some fields
from some visitors (for example a field only editors may see). Hidden fields are left out of
the page entirely, whatever the presentation says.

## Compositions: writing with parts

A **composition** field holds content as a list of **parts** — paragraphs, headings, lists,
quotes, code, separators, images, files, tables, other items shown inside the page ("embedded
items"), and the containers *columns* and *group* that hold parts of their own. Add one to a
content type on its structure page (field type **Composition**). Its settings (JSON, all
optional):

```json
{ "format": "basic",
  "kinds": { "paragraph": {}, "heading": { "levels": [2, 3] }, "list": {}, "image": {},
             "embed": { "types": ["content"] }, "columns": { "max": 2 } },
  "max_parts": 200, "max_depth": 3 }
```

* `format` — the text format whose permission authors need to write in the field, and whose
  markup decides which marks (strong, emphasis, code) and links text may carry.
* `kinds` — the kinds of part offered, each with its own settings (heading levels; list,
  table and column counts; code languages; which kinds of item may be embedded). Leave it out
  to offer every kind.
* `max_parts`, `max_depth`, `max_bytes` — limits on the whole composition.

The content is stored as data, never as markup, and checked on every save. Embedding an item
needs that you may view it; an embedded item cannot be deleted while a composition shows it
(the item's References page lists where). Images and files follow the same rules as image and
file fields (you attach your own uploads, or any with *Administer media*).

**The composer.** Everything works from the keyboard. *Add part* (or `/` in an empty
paragraph) opens the list of kinds: arrow keys move, Enter picks, typing narrows it, Escape
closes. Each part has *Move up*, *Move down*, *Move into the container above*, *Move out* and
*Remove* buttons. In text: Ctrl+B, Ctrl+I and Ctrl+E mark the selection, Ctrl+K links it, Enter
starts a new paragraph (Shift+Enter a line break), Backspace removes an empty paragraph.
Ctrl+Z undoes and Ctrl+Shift+Z (or Ctrl+Y) redoes. Pasting always inserts plain text.

**Drafts.** While you edit, your changes are saved every few seconds as a *working copy* that
only you can see; nothing is published until you press Save. If you leave the page and come
back, the form offers your changes back (and says so when someone else saved the item in the
meantime: restoring then replaces their values with yours when you save). Working copies are
deleted after a save, and after 30 days.

With the same item open in two windows, the first to save keeps its working copy: the other says
that the draft was changed elsewhere and writes nothing over it. Reload it to go on with that
draft.

**Preview.** *Preview* saves your working copy and opens it in a new window exactly as the
public page would show it (pick another presentation there). Only you can open it; it is never
stored by a cache or indexed by search engines, and it follows your edits while it is open.

**Share a preview.** With the permission *Share previews* the edit
form of an item or a translation has *Share a preview*. There you make a link that shows the item
to somebody without an account while its newest version is not public: an item nobody published, or
a version that waits in a review stage. Copy the address at once: it is shown only then.

- The link shows the newest **saved** version and follows later saves, so a reviewer sees your
  corrections. A bar at the top of the page says that it is a preview and until when.
- It works for 7 days unless you choose otherwise. **Content → Scheduled** holds the longest time
  the site allows (30 days at first, 90 at most; *Administer publishing*).
- It ends sooner when you withdraw it, when the version is published, when the item is deleted, and
  when its maker loses the permission or their account, sets a new password or signs out everywhere.
  It ends too when the maker or an administrator ends the session it was made in; just signing out
  does not end it.
  One made with an API token ends with the token too, and an agent's when the agent is paused. It does
  not come back. A later draft needs a new link.
- A link also shows an item that visitors may not see even once it is published.
- Whoever has the link sees what a visitor would: no field hidden from visitors or from the link's
  maker, and no other unpublished item. Anybody it is passed on to sees the same.
- The page lists the item's links with who made each, until when it works and when it was first
  opened. You can withdraw one or all, whoever made them. The links you made yourself, to any item,
  are under **Sign-in security** (`/account/security`), where you can withdraw them too.

## Designed pages

The page designer lets you build a page on the page itself: add parts, move them, and change how
they look. It is part of Corlith; there is nothing to install.

**Make a page.** A new site has the content type **Designed page** for it. Choose
**Content → Add Designed page**, type a title and press **Design this page**. That saves the item,
unpublished, and opens the designer. The button stands on the form of every item whose type can be
designed. **Publish** in the designer shows the page to visitors.

A site made before this content type existed does not get it by itself. **Structure** offers
**Add “Designed page”** there while no content type can be designed. One press adds it (needs
`structure.administer`).

**Another content type.** Add a field to it on **Structure**: field type **Composition**, one value,
and tick **Pages can be designed**. Tick **Translated per language** too if your site has several
languages. Three things to know:

- The type of an existing field cannot be changed. A `body` field that holds plain or formatted
  text stays what it is; add a second field beside it.
- Text already written is not carried over. Copy it into the designer by hand, then empty or remove
  the old field. Removing a field deletes what is stored in it.
- A Composition field you already have needs only the tick. What is in it appears in the designer.

**Who may do what.** Administrators may do everything here. Give other roles what they need on
**People → Permissions**; a role also needs the right to edit the items.

| Permission | With it | Without it |
|---|---|---|
| **Design pages** (`design.use`) | Add, move and remove parts, change their look, put in ready-made and kept sections | Words, pictures and links can still be changed in the designer, nothing else |
| **Keep sections and pages for others** (`design.starters`) | Keep a section, a page or the usual look of a part for everybody; rename and remove them; bring them in from a file | Those kept can be used, not changed |
| **Change site styles** (`design.site.administer`) | Colours, text styles, spaces, shared styles, usual looks and screen sizes of the whole site; choose which parts are on offer; count where parts are used | Site styles can be used on a page, not changed |
| **Put parts over the page** (`design.overlay`) | Parts that stay in place while the page scrolls, or lie over others | See *Over the page* below |

Whoever chooses pictures in the designer also needs **Upload files** (`media.upload`): without it the
media library is closed to them, and the example pictures of ready-made sections are left out.

**Start from something.** On an empty page, **Start from a page** offers whole pages: home, about you,
services and prices, contact, one offer, opening soon and others. **Add → Sections** holds ready-made
sections. Their words, numbers and pictures are examples. **Examples left** lists those you have not
changed yet, and you are asked before you publish them. **Keep for later…** in the menu of a part keeps
it for other pages of the site; **Keep the page as a start for others…** keeps the whole page. Pages
that use a kept section have a copy: changing one does not change the others.

**Screen sizes.** Choose **Wide screen**, **Tablet** or **Phone** in the bar. A look you set for a
smaller screen applies there and on smaller ones; the wide screen stays as it is. A part can be hidden
on some screens. It is still in the page, where anybody can find it, so do not hide secrets that way.
**Site styles → Screen sizes** changes the widths and adds more.

**Site styles.** Colours, text styles, spaces, corners and shared styles with a name, used by all
designed pages. Change one and every page that uses it changes. They are saved apart from the page,
with **Save for the whole site**. The colours and fonts of the theme are changed in the theme.

**Drafts.** What you do is saved as your own draft every few seconds. Visitors see nothing of it until
you press **Publish**. **Save without publishing** keeps it for the other editors as well. If somebody
else publishes the page meanwhile, yours is not put over theirs: open the new version and choose.

**Versions.** **History** lists the steps since you opened the page, which you can go back to, and the
**Saved versions**. A version can be looked at, compared and brought back.

**Show without design**, in the settings of the page, gives visitors the words and pictures in the
theme's plain look. The design is kept and comes back when you clear it.

**Translations.** A translation has its own words and shows the design of the original, so a change of
look is made once, on the original.

**Problems** lists what should be put right on the page: pictures without words for people who cannot
see them, text that is hard to read, levels of headings left out, links that lead nowhere, and more.
Press one to go to its part. For all pages at once, `corlith design check` lists those that show a file,
an item or a plugin's part that is gone. It changes nothing.

**Keyboard.** Everything can be done without a mouse. The most useful keys (Cmd instead of Ctrl on a Mac):

| Keys | Do |
|---|---|
| Up, Down | Previous or next part |
| Left, Right | What is around a part, or inside it |
| Enter, Esc | Edit the text; leave it, then select what is around |
| M, then arrows, Enter | Move a part; Esc puts it back |
| Alt and arrows | Move a part one place |
| W, then arrows | Change its width |
| Shift F10 | Menu of the part |
| Ctrl D, Delete | Duplicate, remove |
| Ctrl C, Ctrl X, Ctrl V | Copy, cut, paste, also between pages |
| Ctrl Z, Ctrl Shift Z | Undo, redo |
| Ctrl K | Find a part, a command or a page |
| F6 | Next panel |

All of them are listed under **Keyboard shortcuts** in the designer. M, W and H can be switched off
there.

**As the home page.** Publish the page, then choose it as the [home page](#the-home-page).

**Not there yet.** Designed headers and footers; films of other sites as a part of a page; showing a
part only to some visitors or at some times; a design of its own for one language; and website kits (a whole site's pages and styles in one
file).

- **Over the page.** Parts that stay in place while the page scrolls, or lie over others, need
  the permission **Put parts over the page**. Even with it, a part lies *under* the site's
  header, its announcement and its messages, so nobody can lay a sign-in of their own over
  yours. To do without the header on one page, set **Around the page** to
  **Nothing**. Panels and dialogs a visitor opens still open over everything.
  What such a part says and where it leads can be changed only with the same permission, so a
  bar somebody was allowed to place cannot be turned into something else by others who edit
  the page. Its translations are held to the same: only with the permission can a
  translation say something else there than the original does.
- **How much one page shows.** All listings of a page, with the blocks round it, show 200
  entries together, and its terms are counted for 200 terms. A listing with no entries left
  shows its title and a link to its own page. The designer names the parts that go over this among the
  *problems* of the page; visitors see fewer entries, and terms without numbers.

## Dates and times

A site has one time zone. Once it is chosen, every page shows dates and times on that clock, to
everybody: visitors, editors and administrators, wherever they are. Times you type into a date and
time field are on it too.

- **A new site** is asked for its time zone when its first administrator is made with
  `corlith user create` (see the [command line guide](command-line.md#people-and-roles)).
- **A site without one** shows each reader their own time, in fields too. Publishing schedules are
  in UTC then, and say so. The dashboard asks whoever may choose (*Administer publishing*) and
  suggests the time zone of their browser.
- **To choose or change it**, open **Configuration**, *Site time zone*. Without the right to open
  Configuration, you find it on **Content → Scheduled**.
- **What is already planned does not move.** A schedule is kept as a moment, so it runs when it
  would have run, and shows as another time of day on the new clock. Saving the time zone tells you
  how many there are. What plugins do daily or weekly follows the new clock.

## Scheduled publishing

With *Schedule publishing*, the edit form of an item shows *Publish at* and *Unpublish at*. The
times are in the site's [time zone](#dates-and-times), UTC until one is chosen, and stored in UTC. When a time comes, the change is made with your
rights **as they are then**: if your account was blocked, lost *Schedule publishing* or may no
longer edit the item, nothing happens and the audit log records why. *Publish at* publishes the
version you saw: if you save the item again yourself, in its form or through the web API, that version
is published; if anybody or anything else changes it, an agent or a plugin in your name included, nothing is
published until you set the time again. **Content → Scheduled**
lists what is waiting. For a content type with review stages a schedule makes the set's chosen
move instead (see the next section).

## Review stages

A content type can pass through **review stages** before and after it is public — for example
*Draft → In review → Published → Retired*. **Review stages** (`/admin/stages`, permission
*Define review stages*, which only administrators can grant) lists the **stage sets**; each set
says:

- its **stages**, each either **live** (items in it are published) or not;
- the **starting stage**, which is not live: new items begin there, and so does the next
  version of a published item;
- its **moves**: from one or more stages to one other, each with its own permission (listed
  under **Roles** as *<set>: <move>*). A move into a live stage publishes; a move out of one
  takes the item down. A move may stay in a live stage (to republish changes directly), never
  in one that is not live — saving there needs no move. A move can **need a note** (shown in
  the history), and can follow the **own-work rule**: nobody who changed the version since it
  was last published may make it, not even an administrator;
- the content types it covers (each content type uses at most one set), and optionally which
  moves *Publish at* and *Unpublish at* schedules make.

**Working with stages.** On the edit form of a staged item the *Published* box is replaced by
the item's stage, a choice of the moves you may make (made together with your save), the moves
of the published version (such as *Retire*, which may ask for a note) and the item's history —
who moved it, when, from where to where, and with what note. When you change a **published**
item, your save does not change what visitors see: it becomes the item's **pending version**,
in the starting stage, while the published version stays public. Others who may view
unpublished content see and continue the pending version; a move into a live stage publishes
it. **Content → Awaiting review** lists the items waiting in a stage you may move them out of.
The content list can be filtered by stage.

**What cannot happen.** Nothing publishes or unpublishes an item of a staged content type
without a move its maker holds: not the form's save, an autosave, a preview, a revert (which
restores values, never the published state), a translation, the web API, a plugin or a hook,
nor a schedule (which makes the move its account may make **when it runs**, checked again
then, own-work rule included). A pending version is shown only to those who may view the item
unpublished; every public page, list, listing, feed, search and sitemap shows the published
version. Translations have their own stage; a translation of an unpublished item still shows
only once the item is published.

**Changing a set.** A stage an item is in cannot be removed, nor made live or not live; a
content type with pending versions cannot leave its set; a set whose stages are in use cannot
be deleted. Adding a content type to a set puts its existing items in a stage without changing
whether they are published (published ones in the first live stage, the others in the
starting stage). The same checks apply to a configuration import (`stage_set.*`, owned by
*Define review stages*), and removing a move removes its grants — so does changing what a move
does (where it starts, where it goes, whether that stage is live, the own-work rule or the
note): grant it again after such a change. Moves into a live stage publish, so only
administrators can grant them. Renaming a content type keeps it in its stage set.

**Addresses and page metadata of a published item in review.** A manual address, the page's
title, description and *Hide from search engines*, and the menu link of a published item change
only in a save that publishes it (a move into a live stage); otherwise the form refuses them,
so nothing the reviewers have not seen becomes public. A plugin's change of a published item
waits for review as a pending version, like anyone's.

## Terms

**Terms** (`/admin/terms`) are how content is filed: a **term set** ("Topics", "Regions") holds
terms arranged as a tree, up to 8 levels deep.

- **Add a term set** on the Terms page (needs `structure.administer`). A term set is a content
  type of the `term` kind: you can add fields to it under Structure, give it presentations and
  entry forms, and export it as configuration. Terms themselves are content: they are not
  exported.
- **Add terms** with **Add a term to …**, and edit them like any item (revisions included).
  Who may add, edit and delete the terms of a set is set per set on the Permissions page
  (`term.<set>.create`, `edit own`, `edit any`, …). Published terms can be seen by everyone.
- **Arrange the tree** on the set's page with the keyboard: every term has move up, move down,
  indent and outdent buttons. **Save the arrangement** checks the whole tree first: a term
  cannot end up below itself, and the tree cannot get deeper than allowed.
- **Deleting a term** moves its children to the top level. A term that content refers to cannot
  be deleted while it does (as for any referenced item).
- **Filing content.** Add a field of type *Entity reference* with target type `term` and the
  set in its target subtypes. In the entry form, edit it with **Pick from the term tree** or
  **Type term names**; with `{"create_new": true}` an editor who may add terms to the set can
  add one by typing its name.
- **Term pages.** Every term has a public page at `/term/<id>` listing the published content
  filed under it that the visitor may see, 20 to a page, and the terms below it. Visitors only
  ever see, and count, what they may view.

## Files and images

**Media** (`/admin/media`) is the library of uploaded files. It needs one of two permissions,
both restricted (only administrators grant them):

- `media.upload` — upload files and images, see your own uploads, and delete your own files
  that nothing uses;
- `media.administer` — see every file, private ones included, and delete any file nothing uses.

Neither can be granted to the built-in `anonymous` or `authenticated` roles, not even with
confirmation: where sign-up is open, anyone can become a signed-in user, and uploading is for
people you trust. Create a role (an *Editor*, say), grant it `media.upload`, and assign it to
the people who write content.

- **Uploading.** Upload from the library page or straight from a file or image field of the
  content form; a progress bar shows the upload. Each file is checked from its contents: its
  real type must be allowed and must match its name and what the browser said it was; web pages,
  scripts and programs are always refused; SVG images (only if the site allows them) must pass a
  strict check and are always downloaded, never shown in the page; images are checked against
  decompression bombs and re-encoded, which drops hidden metadata such as GPS positions. The
  file's name is only a label: it is never used to store the file. Too many uploads at once
  (per person, per address or for the site) are refused with "try again shortly".
- **Public or private.** A public file can be fetched by anyone with its address. A private
  file is sent only to its uploader, to people with `media.administer`, and to anyone who may
  view an item that shows it, or the field of an account card that does; to everyone else it does
  not exist. Pages of items that show a private file are never cached.
- **Alternative text.** Image fields ask for a short description of the image for people who
  cannot see it. It is required unless the field says otherwise.
- **Only your own uploads** (or files with no owner) can be attached to content, so nobody can
  attach someone else's upload by guessing its id. Editing someone else's item keeps the files
  it already shows.
- **Deleting.** A file is deleted only when nothing uses it; its page lists where it is used.
  Files uploaded but never used are deleted automatically after a grace period (six hours by
  default).
- **In formatted text.** Formats that allow images (`rich`, `markdown`) may show this site's
  files by their address (`/files/<id>`); images from other hosts follow the text format's
  image hosts.

Every upload, refused or not, and every deletion is recorded in the audit log (`media.upload`,
`media.delete`).

### Image renditions

A **rendition** is a smaller copy of each picture that the site makes: pages show the one that
fits the screen, and a presentation can ask for one by name. With `media.administer`, open
**Image renditions** on the Media page (`/admin/media/renditions`).

- **Add** one with a name (lower-case letters, digits and underscores; it cannot be changed
  later), up to eight steps (fit inside, stretch, fill and trim, cut out), a format and a
  quality. A site keeps at most twenty: every upload makes each.
- **Change** one and its copies are made anew; the old files are removed. Addresses that pages
  held for the old copies stop working.
- The **sample** shows a public picture of the library in the saved rendition. Save first to see
  a change.
- A rendition that a presentation names is not deleted: the page says where, with a link.
  Choose another size there first. An import or an undo that would remove it is refused too.
- Changes are recorded in the audit log (`media.renditions.update`), can be undone there, and
  move between sites with [export and import](#configuration-export-and-import)
  (`media.renditions`).
- The tools `media.list_renditions`, `media.add_rendition`, `media.change_rendition` and
  `media.remove_rendition` do the same from the command line, the web API and for agents.
- If the server's settings file sets `[media] renditions`, that list decides and the page only
  shows it.

## Addresses, redirects and menus

*Written, awaiting independent verification.*

**Addresses (aliases).** Every content item has an internal address, `/content/<id>`. Give it
a readable one in the content form's "URL alias" section: tick "Set the alias by hand" and
type it (`/about/team`). What you type is cleaned: lower case, letters and digits kept, every
run of anything else becomes `-`, accents are removed (switch transliteration off in
**URL aliases → Settings** to keep them). If another page already has the address, yours
gets `-2`, `-3` and so on; the confirmation message names the address given. Addresses that
start with a part the site uses itself (`/admin`, `/login`, `/content`, `/plugins`, …) are
refused. Visiting the internal address of an item with an alias takes the visitor to the
alias. Terms work the same way: a term's internal address is `/term/<id>`, and the term's
form has the same "URL alias" section (and "Add to menu"). Terms and content items share one
set of addresses: a term never takes an address a content item has, nor the other way round.

**Patterns.** In **URL aliases → Patterns** give a content type an alias pattern such as
`articles/{created_year}/{title}`: new items get it, and an item whose alias was generated
follows its title when the title changes (an alias set by hand is kept). The page title and
description patterns (`{title} | {site}`) are used when an item sets none (the browser's title
adds the site's name only where the title does not already begin or end with it). The tokens are
listed on the page; an unknown token is refused when you save. **Regenerate aliases** brings
existing items and their translations in line with the patterns in the background; the page shows its
progress (counted in items), and the audit log gets one record for the run.
Term sets have patterns too, in their own group on the same page: `topics/{parents}/{title}`
gives "Rust" under "Languages" the address `/topics/languages/rust`. `{parents}` names only
parents a visitor who is not signed in may see (an unpublished parent, or one hidden by field
access, is left out together with everything above it), so an address never gives away a
hidden term. When a term moves in the tree or is renamed, the addresses of the terms below it
follow in the background, and their old addresses redirect to the new ones.
An address that names parents answers only while each of them may be seen; when you type a
term's alias by hand, it keeps depending on a parent as long as the path still names it by a
word of its title, by the title's initials or by a part of the address it replaces. A parent
named only another way (another abbreviation such as `/falc/…`, a number written out, a
translation of its title, words reordered or misspelt) is no longer checked: if that parent is
hidden, the path you typed may still show what you wrote of it.

**Addresses naming two items.** Older releases could store one path for two items, for
instance one in French and one for every language. **URL aliases** lists such addresses above
the table, with what holds each one: give all but one of them a new address. You see the title
of an item, or of a translation, only if you may view it.

**Audit.** Every change of an item's address or page metadata is in the audit log
(`paths.alias.update`, `paths.alias.delete`), with who made it, whether it was made on this page,
in the content form or by a save. That an address is now typed by hand, or follows the pattern again,
is recorded too. Of page metadata the log says which parts changed, not the texts. The record of a deleted
item says how many redirects went with it and whether it had metadata. A regeneration, and the job that
brings the terms below a changed term in line, are recorded with counts; one that was stopped and ran
again has a record for each attempt.

**Redirects.** When an address changes, the old one keeps working: it answers with a
permanent redirect to the page. Under **Redirects** you can also make your own from any free
path to a path on this site (permission `redirects.administer`) or to another site (also
the restricted `redirects.external`), with status 301, 302, 307 or 308. Redirects that would
loop, or chain through more than five redirects, are refused. Uses are counted; automatic
redirects nobody used for a while can be deleted from the same page.

**Menus.** **Menus** holds the main and footer menus and any you add. A link points at a
content item or a term (it shows its current address, and its title in the visitor's
language when you leave the link text empty, and is hidden from visitors who cannot see it),
a path on this site, or an `http`, `https`, `mailto:` or `tel:` address. You can link only
items and terms you can see yourself. On a term's page its menu link is marked as the
current page and the breadcrumbs follow the menu, as for content. Use
the Move up, Move down, Indent and Outdent buttons to arrange the tree (they work from the
keyboard). A content item can also be put in a menu from its form ("Add to menu",
permission `menus.administer`). Public pages show the main menu in the header, the footer
menu in the footer, and breadcrumbs.

**Page metadata and search engines.** The content form's "Page metadata" sets the page title
and description used in search results and link previews, and "Hide from search engines"
(`noindex`, and the page is left out of the sitemap). `/sitemap.xml` lists the front page,
the listing pages that need nothing from their address and are not hidden from search engines,
and every published page and published term page visitors can see, in each language; `/robots.txt` is edited under **URL aliases →
Settings**. Patterns, settings and menus travel with configuration export and import;
aliases, redirects and per-page metadata are content and do not.

## Languages and translations

**Languages** (needs **"Configure languages"**, which only administrators grant) lists the
site's languages. Each has a code (a BCP 47 tag such as `fr`, `pt-br` or `ar`, kept in lower
case), its name in its own language, a writing direction, whether it is enabled, and an address
prefix (by default its code; the site language has none). The **site language** is used for
unprefixed addresses and new items. Visitors' languages are chosen by the address prefix first;
you may also let the host name (with a host name per language) or the browser's preferred
languages choose. A disabled language keeps its translations but shows none of them, and no
address leads to it. A language that content is written in cannot be removed (disable it
instead), and a prefix may not be the start of one of the site's own addresses (`admin`,
`content`, `theme-assets`, `theme-tokens`, …). Changes are audited and travel with
configuration export and import.

**Translatable fields.** In a content type's fields, tick **"Translated per language"** for each
field whose value differs per language (a body, a caption). Every other field is shared by
every language and changed on the original only. Titles and the published state are always per
language.

**Translating** is described in the [translators guide](translators.md): an item's
**Translations** page lists its languages; adding or editing a translation uses the content
form, showing the per-language fields only. Give translators **"Content type: translate any"**
(or **"translate own"**) and **"Translate into Language"** for their languages; editors who may
edit an item may translate it into any language. Deleting an item deletes its translations.

**What visitors see.** In each language, the item's published translation; otherwise the
languages in that language's fallback order (set in the language settings' `fallback`, for
example German readers shown French before the original), otherwise the original. Every public
page names its language and direction, lists its published versions as `hreflang` alternates,
offers a language switcher, and has a canonical address with its prefix; each language has its
own sitemap (`/sitemap.xml` lists them all).

**The admin's language.** Accounts holding **"Choose the admin's language"** (every signed-in
account by default) pick their own admin language in the top bar; the admin is then shown in
that language and direction: its texts, messages after saves, validation messages, menu labels
and permission names.

**Account mail** (sign-up, password reset, two-step codes, notices of a changed password) is
written in the account's own language choice when it made one, else in the language of the page
the request was made from, else the site language — only ever one of the site's enabled
languages.

**The web API** answers in the language its `language` parameter or the `Accept-Language`
header asks for, and reads and writes translations as sub-resources of their item (see the
[web API guide](web-api.md#languages)).

**The interface's own texts.** Corlith ships its texts in English and French (an unreviewed
machine translation); other languages show English until a catalogue exists (see the
[translators guide](translators.md)). Numbers, dates and plurals follow each language. Under
**Interface text** (needs **"Override the interface's wording"**, which only administrators
grant), you can give any message other wording in any language for this site; overrides are
configuration (exported and imported, audited).

**Translating configuration.** Labels, titles and help texts you configure — content type and
field labels and descriptions, menu link titles, listing titles, descriptions, empty text and
visitor filter and sort labels, placement headings and text pieces, review stage and move
labels, presentation and entry form section labels and help texts, and the site name — can be
translated per language without copying the configuration. Each of those configuration pages
has a **Translate** link to **Configuration translation**, which shows each text beside its
translation. A translation changes text only, never anything a text controls (addresses,
permissions, field types, criteria). Grant **"Translate configuration into Language"**
(restricted, one per language) to the people who translate it; every change is audited, and the
translations travel with configuration export and import (a translator's export holds only
their languages' translations). A text left untranslated shows the original. The administration
shows translated stage labels in the content list, the review queue and an item's form, and offers
a listing under its translated label with its key in brackets; the pages **Listings** and **Review
stages** themselves show the originals, which is what you change there.

## Themes: how the public pages look

**Administration → Themes** (`themes.administer`; installing and removing packages also needs
`plugin.administer`). A theme is a signed package of stylesheets, images and fonts; it runs no
code and cannot change the administration or the sign-in pages' forms. Without a theme the site
uses Corlith's built-in look.

1. **Install** the package with the upload form (or `corlith plugin install`). It is checked
   whole — every file by its contents, every stylesheet against Corlith's rules — and refused
   with the reasons if anything is outside them.
2. **Review and enable** it: the same consent dialog as a plugin (a theme asks for nothing), with
   your password.
3. **Preview** it: the public pages show it to you, in this session only, with a notice and an
   *End preview* button. Visitors and other administrators keep seeing the site's theme.
4. **Use on the site**. *Use the built-in look* goes back. Both are on the audit log
   (`theme.activate`).

**Settings** (the *Settings* link of a theme): colours (with a second set for dark mode, checked
for contrast like the first), fonts, the theme's own options and a logo
(a public image from the media library). The page shows the contrast of every text colour pair
as you type; a pair below WCAG AA (4.5:1) is refused when you save.

**Updates** of a theme arrive like plugin updates. One that only changes its files replaces the
running version at once; one that adds a stylesheet, a font, a zone or an option waits for your
review on the themes page (*Review update*); you can roll back to the previous version.

If a theme stops working (its files changed on the server, it was disabled or removed), the site
uses the built-in look and the themes page says why. The site never stops because of a theme.

## Pieces: what the zones show

**Administration → Pieces** (`placements.administer`). A theme's pages have **zones** — header,
navigation, feature, before and after the content, sidebars, footer, an announcement band — and
you place **pieces** into them:

| Piece | Shows |
|---|---|
| Site name and logo | the site's name, with the theme's logo or without |
| Menu | a menu, with the links the visitor may see |
| Text | plain text (no markup) |
| Custom content | an item of the `block` type in its full presentation |
| Term list | the terms of a term set, linking to their pages |
| Listing | the first results of a [listing](#listings-saved-queries-over-content), up to a number you choose |
| Search | a search form that sends visitors to the [search page](#search) |
| Plugin piece | a list of links a plugin offers through its `<plugin>.piece` hook |

Add a piece (kind and zone), give it an optional heading, and say where it shows: pages
(`/about`, `/blog/*`, or *every page but those*), kinds of page (home, item, term, listing,
search, error, account), content types of item pages, visitors with certain roles, languages. Move pieces up and
down with the buttons (keyboard only is enough); a zone with no pieces shows its default (the
site's name and logo, the main menu, the footer menu). *Save the pieces* stores them all at once,
on the audit log (`theme.placements.update`).

A piece never shows something its visitor may not see: a custom content piece needs the
visitor's permission to view the item (grant `block.view_published` to the roles that should see
published pieces, for example `anonymous`), a menu shows only the links the visitor may follow,
and pieces for one role are never shown to another. Pieces placed in a zone the theme does not
have are kept and shown again under a theme that has it.

To make a custom content piece: add a content type of the `block` entity type under
**Structure**, then create the item under **Content**.

## Listings: saved queries over content

**Administration → Listings** (`listings.administer`, a restricted permission: only
administrators grant it). A **listing** is a saved query over the items of one entity type
(content or terms) and how its results are shown — "the ten newest published articles", "events
in the next 30 days, soonest first", "stories filed under a topic" — defined without code and
kept as configuration (`listing.<name>`), so it is exported and imported with the rest.

A listing has:

- **Content types**: the subtypes it covers (one to ten).
- **Criteria**: conditions that must *all* or *any* hold, in groups up to three deep. A condition
  is on one of the item's own properties — *title* contains, *published* is (or is not),
  *author* is (an account, or *the viewer*), *created* or *updated* before, after or within the
  last so many days, *language* is (codes, or *the page's language*: the language the item was
  written in) — or on a field, with the comparisons its type takes: text (is, is not, one of,
  contains, empty, not empty), numbers (also greater and less than), yes/no, dates and times
  (before, after, within the last so many days), references (is, one of: for a term reference,
  the terms). Formatted text, JSON, files and images cannot be selected on.
  *Whose* says which item a condition is about: the listed one, or the one a reference names,
  such as the stories whose author's *country* is France. It holds when at least one item named,
  and visible to the visitor, fulfils it. One step is followed, along up to three references.
- **Sort order**: up to three keys (created, updated, title, or a field that can be sorted, of the
  item or of the one a reference names: *Author – Title*); none: newest first.
- **Page size** (1 to 50) and **paging** (numbered pages, at most 50; or one page).
- **Visitor filters** and **visitor sorts**: the only things a visitor may change, each with a
  key used in the page's address (`?topic=…`, `?sort=newest`). A visitor filter is on the title
  (contains), the author, the created or updated date (from, until), the language, or a field,
  optionally with a fixed list of choices. Nothing else a visitor sends is read.
- **Address parameter** (optional): a value taken from the page's address, after its path:
  a term (`/topics/<term id>` lists the items filed under it through the field you name; a term
  the visitor may not view is *not found*, as its own page would be) or an author
  (`/by/<account id>`). It can be required.
- **How results are shown**: through a presentation of the items' content types (`summary` by
  default, or one you made under *Display*), or as a table or list of the title and chosen
  fields, those of the items a reference names among them (an author's picture beside a story).
- **Groups** (optional): the page first shows groups of its items, by a field (text, number, yes/no) or a
  reference such as a topic or an author, as a table or a list. Each has the figures you choose, up to
  six: how many items, and the sum, average, least and greatest of a number field, or the first and
  last date of a date field. An item with several topics counts in each. A group links to its items
  when the listing has an address parameter or a visitor filter (*is* or *one of*) on the same field.
- **Text when empty**, and a **page** (optional): its address (a path like `/news`, which must
  not be an item's address, a redirect, another listing's page or one of the site's own routes),
  title, description, *hide from search engines*, a **feed** (Atom or RSS, at
  `<path>/feed`), and *Name this page in the breadcrumbs* of the items it lists (of the
  content types it covers; where several do, the first by key).
- **Web API**: whether `/api/v1/listings/<name>/items` reads it (see the [web API
  guide](web-api.md#listings)).

The form shows a **live preview** of the first page as *you* would see it, and the problems
that keep the listing from saving. Saving checks it against its content types and the site's
addresses, and is on the audit log (`listing.update`, `listing.delete`).

**What visitors see.** A listing never shows anyone something they could not open directly:
every result passes the same check as the item's own page — the visitor's permissions, every
access rule that built-in features and plugins add, published state, and for translations the original's
visibility (a translation is never more visible than its original). Each result is shown in
the version the visitor reads in the page's language, with only the fields they may see. Page
counts count only what the visitor may see; while an access rule of a built-in feature or a plugin decides
on single items, the page shows *previous* and *next* without a total.

**Items named by a reference** that a visitor may not see count as not named: conditions, sort
order, shown fields and groups treat the story of an unpublished author like one without an author.
**Figures** are only of what the visitor may see. While an access rule decides on single items,
figures are shown for up to 200 listed items; where there are more, the groups are shown without
figures and the page says so, since a number could tell of hidden items. Such a rule on the named items
is asked about the newest 200 of them; older ones count as not named, and the preview tells you.

**Fields some visitors may not see.** While a built-in feature or a plugin hides fields of a content type
from some visitors, a listing of that type cannot select, sort or count on its fields (which
items match would tell the hidden values): a listing whose own criteria, sort, groups, figures or parameter use
such a field, of its items or of those they name, shows nothing (the preview says why), and visitor filters and sorts on one are not
offered.

**Terms by key.** A criterion may name a term by its stable key (`key:<term set>/<key>`) in place of its
id, so that the listing means the same on another site; an export writes it so. A key that names
nothing, or a term the visitor may not view, makes the criterion select nothing, *is not* included.

**Feeds** list what a visitor who is not signed in may view — whoever asks — with each item's
title, address and dates, and its author's public name while the site shows bylines.

**Caching.** Pages of visitors who are not signed in are cached like every public page, per
address, choice of filters, sort, page and language, and every change of content or of the
listing is seen at once. Criteria such as *within the last 7 days* change with time alone: a
cached page shows them as of when it was built, for at most the page cache's lifetime
(`cache.page_ttl_secs`).

**In zones**, a *Listing* piece shows the first results of a listing (as many as you choose, at
most its page size), or its first groups, with a link to its page when it has one.

## Search

Visitors search the site at **`/search`** (under each language's prefix too), and a *Search*
piece puts a search form into any zone. A search finds items whose text holds every word typed —
each as the start of a word, so *photo* finds "photographs"; case and accents do not matter;
words shorter than three letters and a few very common English words are left out.

**What is searched** is set on **Search** (`/admin/search`, needs the restricted
`search.administer`): every content type and term set is found by its titles; tick the text
fields (plain, long or formatted text, compositions) whose words should be found too, or leave a
type out of search altogether. Formatted text is searched as the plain text it shows. Saving
rebuilds the index in the background; the page shows its progress, and *Rebuild index* starts one
by hand. Both are recorded in the audit log.

**Who finds what.** A search shows each visitor only what they may view: unpublished items only
to those who may see them, a translation only where its original is visible, and in the page's
language. What decides a result, its place and the quoted text (the *snippet*) is only text the
visitor may see. When a built-in feature or a plugin hides fields of a content type from some visitors (field
access) or changes what is read (load handlers), that type is matched on its **titles only** —
the settings page says so —, so hidden text can never find, move or show an item. The index is
updated within moments of every save; until then a changed item is found by its new text only
after the update, and never by text it no longer has.

At most the 500 most recently changed matching items of each kind are considered, ten results a
page by default (the page size is a setting). Each visitor may search about 30 times a minute
(signed-in accounts 60); past that the page asks them to wait.

**In the admin**, the content list's *Search text* box searches the full text of what you may
view, in every language, most relevant first.

## Text formats

A formatted-text field stores what the author wrote and the **text format** it is written in.
The format decides what the text becomes on the page: which filters run (paragraphs from line
breaks, Markdown, links for bare addresses, heading anchors) and which markup is kept.
Everything else is removed by the sanitiser, whatever the format says: no format can keep
scripts, styles, event handlers, forms, frames or embedded objects.

| Format | Keeps | Who may use it by default |
|---|---|---|
| Plain text (`plain`) | Nothing: all markup is shown as text; paragraphs, line breaks and links are added. | Every signed-in user |
| Basic HTML (`basic`) | Paragraphs, emphasis, links, lists, quotes, code and headings 2–6. | Every signed-in user |
| Rich HTML (`rich`) | Basic HTML plus images, tables, figures and more, with heading anchors. | Nobody (grant it) |
| Markdown (`markdown`) | Markdown, kept to what Rich HTML keeps (no heading 1). | Nobody (grant it) |

- **Who may write in a format** is its permission, `text.format.<name>.use`. A format that keeps
  more than Basic HTML has a *restricted* permission: only administrators grant it, never to
  visitors who are not signed in, and to every signed-in user only after confirming. The
  content form offers only the formats you may use. When you edit something someone else wrote
  in a format you may not use, you can change its other fields and keep that text as it is;
  changing it, or restoring it from a revision, needs the permission.
- **Preview** in the content form shows the text exactly as the page will (the server renders
  it with the same rules).
- **Text formats** (`/admin/text-formats`, needs `text.administer`) lists the formats. A
  format's page shows what it keeps and lets you change its name, filters, kept elements and
  attributes, link handling, image hosts, size limits and who may use it. Every change is in
  the audit log. Making a format keep more (an element, an attribute, a kind of address, an
  image host, a larger limit, or no longer escaping markup) needs an administrator; making it
  stricter does not.
- **Links to other sites** ask search engines not to follow them, unless the format is changed to
  leave that out. Links to pages of this site never do, also when the site's whole address is
  written. In comments and the like, links to other sites are always marked as a visitor's.
- **Images** in Rich HTML and Markdown come from this site only, unless the site's operator
  lists other image hosts (`[text] image_hosts`, see the self-hosting guide) and the format
  allows them. Images are loaded lazily, send no referrer, and sizes above the format's limit
  (2000 pixels by default) are removed.
- Formats are configuration: [export and import](#configuration-export-and-import) carries them
  (`text.format.<name>`), and an import that makes a format keep more needs an administrator.
- If a format is deleted (only an import can), text written in it is shown as plain text. The
  import's preview and its dry run say how many items are still written in it.

## Site configuration

**Configuration** (`/admin/config`, needs `config.administer`) has two parts.

The site settings are the site name and slogan, what the [home page](#the-home-page) shows, the
content type its list is limited to, the icon in the browser tab, and whether visitors are offered a
**Log in** link.

Error pages (not found, not allowed, failures) are drawn on the server like other public pages,
for visitors who are not signed in, and say no more than the status.

### The home page

The address `/` lists the newest published items, of one content type if you name it under **Front page
content type**. Under **Home page** you can choose one content item instead, designed or not, or a
listing, and **The list of published items** brings the list back.

- What you choose then has one address, `/`. Its own address and links to it lead there; menus, the
  sitemap and search engines name only `/`. When you choose something else, its own address works again.
- In each language, the home page (`/fr`) shows the item's translation, or the original where there is
  none.
- While the item is not published, and after it is deleted, `/` shows the list. Visitors who may not see
  the item get the list as well, without it.
- A plugin that closes the item or the listing's page, with a password or until a date, closes `/` in
  the same way.
- Blocks placed only on the front page stay there.
- Its title and description for search engines are those of the item or the listing.
- The pages of a listing (`/?page=2`) and its feed (`<path>/feed`) keep working.

### Configuration export and import

Configuration is content structure (subtypes and fields), the site settings and plugin settings.
You can export it as a `.tar.gz` of YAML files, one per document, and import it on another site.
This is how you move a structure from a test site to the live site.

- **Export** downloads only the parts you administer. Secret plugin settings appear as
  `[secret: kept as stored]`.
- **Import** has two steps. First **preview**: you upload the archive and Corlith shows what it
  would create, update and delete. Nothing changes. Then **apply**: you confirm the preview
  and enter your password (see [Confirm with your password](#confirm-with-your-password)).
  Applying uses the same archive you previewed; a different one is refused.
- Importing is all or nothing. If any document is invalid, nothing is applied. The preview
  also reports subtype renames or deletions that plugins would block.
- An import makes the stored configuration match the archive, in the parts you administer.
  Subtypes that are not in the archive are deleted. Read the preview.
- What an archive can contain depends on your permissions: `system.site` needs
  `config.administer`, `subtype.*` needs `structure.administer`, `plugin.<id>.<key>` needs
  `plugin.administer`, and `text.format.*` needs `text.administer` (and an administrator when
  the import makes a format keep more). A document you do not administer refuses the import.
- Archive size is limited (4 MiB compressed). Documents site-local to a server are never
  exported or imported.

Operators can do the same from the command line with `corlith config export` and
`corlith config import --dry-run`. From the command line an import can also take only some
documents: `corlith config import ./config --only system.site` imports `system.site` and leaves
every other stored document as it is (nothing is deleted).

Content, terms and menus have commands of their own, with the same checks as the content form:
`corlith content types`, `corlith content list article`, `corlith content show article <ID>`,
`corlith content create article "A title" --values '{"body": {"value": "Words.",
"format": "plain"}}'` (made unpublished; on a site made before 2026-12-24 the body is plain text,
`"body": "Words."`),
`corlith content update article <ID> --title "Another"`, `corlith content publish article <ID>`,
`corlith content unpublish article <ID>`, `corlith content delete article <ID>` (both of these
ask for confirmation), `corlith content revisions article <ID>`, `corlith content revert article
<ID> <REVISION>`; `corlith term list|create|update|delete tags …`; and `corlith menu list`,
`corlith menu add main about --title About --path /about`, `corlith menu update main about
--position 2`, `corlith menu remove main about`. Each is a tool, so scripts and agents have it
too (see the [tool reference](tool-commands.md) and the [agents guide](agents.md)); `--dry-run`
says what a change would do. Every save is a revision that names who made it and the command.

**Keys.** An item or a term can have a **key** — lower-case letters, digits and `_`, unique within
its type — so you can name it the same way on every site: `corlith content create page "About"
--key about`, then `corlith content show page key:about`, `corlith content publish page
key:about`, and in a menu `corlith menu add main about --item key:page/about`. Giving or changing a
key needs the permission `content.set_keys` (whoever holds it decides what a key names). A key is
never reused: once an item's key is changed, or the item deleted, no other item of the type can
take it. So `content update --set-key` only gives a key to an item that has none; changing one is
`corlith content rekey page key:about welcome` (`term rekey` for a term), which asks for
confirmation and is refused to API tokens and agents. If a retired key must name a new item, the
operator releases it: `corlith content release-key page about` (`--term` for a term set), which
asks for confirmation and is recorded in the audit log (`content.key_release`). A menu link's key
is its own `id`.

The content form has a **Key** field too, for whoever may give keys: fill it in to give an item its
first key. Once an item has one, the form shows it and does not change it.

**Keys in configuration.** Every site gives an item another id, so configuration that travels
between sites names content by its key. In the exported files, a menu link says

```yaml
target: { kind: item, id: key:page/about }    # a term: { kind: term, id: key:tags/rust }
```

and a piece in a zone `piece: { kind: content, item: key:promo/spring }`. You need not write this by
hand: `config export` names an item by its key wherever it has one and you may view it, and by its
id otherwise. So give the items your menus and zones show a key before you export. An import takes
both forms. The item need not be there yet: until an item has the key, and for visitors who may not
view that item, the link or the piece is simply not shown, and it appears by itself once the item
does. `corlith doctor` lists the keys that name nothing you may see, and so do the menu editor and the
**Pieces** page.

### Content files

The operator can keep a site's content in a directory of plain files — in version control,
beside the configuration — and load it into another site:

```sh
corlith content export ./content          # write every keyed item, term and menu
corlith content import ./content --dry-run # what would be created or updated
corlith content import ./content           # do it
corlith content prune ./content --dry-run  # what has a key but no file, and its digest
corlith content prune ./content --yes --expect <digest>
```

- **What is written.** One file per item or term that has a key, named by its type and key
  (`content/page/about.md`, `term/tags/rust.md`), and one per menu (`menu/main.yml`), plus
  `corlith-content.yml`, which names the format and the types and menus the files cover. An item
  file is YAML front matter — `type`, `key`, `title`, `published`, `created`, `body_format` for
  formatted text, `address`, `stage`, `values` for the other fields, `kept` and `translations` — then the body field's text. A reference is
  written `key:<type>/<key>`, a menu link names its item `item: page/about`. No id, no owner, no
  account, no secret and no date but `created` is written, and the files come out in the same order with the
  same bytes every time, so a diff shows only what changed. An item without a key is not written
  (export says how many), nor a link to one. A value export cannot write — a
  reference to an item without a key (one element of a list is enough), a file or image, a
  composition — is named under `kept`: an import leaves it as it is (export lists each).
- **It is your full copy.** Export writes every keyed item whatever its state: unpublished
  items, an item's draft in review (the version an edit builds on) and values that access rules
  hide from visitors are all in the files. The file of an item with a draft in review holds the
  draft and its `stage`, beside the `published` of the item itself. A site where the type has no
  review stages refuses such a file, so that nobody publishes the unreviewed draft by loading it:
  finish or drop the reviews first, or give the other site the same stages. Keep the directory as private as the database, and
  know that whoever can read the repository can read all of it. Each export is recorded in the
  audit log.
- **Translations** are in their item's file, under `translations` by language: `title`,
  `published`, `address`, `stage`, `body_format`, the `values` each language has of its own, `kept`,
  and the body as `body`. The other site must have the language. A value every language shares is
  the item's, and refused in a translation.
- **Addresses.** `address` is the one somebody typed for the item or the translation; one made
  from a pattern is not written, because the other site makes its own. An import gives exactly the
  address the file says, and the old one redirects. It is refused when another item, a redirect
  or a page of the site has it. An item's own address answers in every language, a translation's
  only in its own: translations of two items into different languages may have the same address, and
  so may an item and its own translation. The dry run says the same as the import. An address a file
  gives comes before one a pattern makes: when the title of another item of the same import would
  make the same address, that item gets it with a number behind (`/story/omega-2`), in whatever order
  the files are imported.
- **Review stages.** `stage` is the stage the written version is in. An import gets it there by the
  moves of the stage set, each recorded as a move of the operator with the note that content files
  made it. It never makes a move that needs somebody else than the author, and never passes
  through a published stage on the way to another. So not every export can be imported on another
  site as it is: the file of a new item in a stage that is reached only through a published stage (an
  archive, say) or only by somebody else's move (an approval) is refused, and with it the whole
  import, because nothing is written when a file is refused. Take `stage` out of that file (and set
  `published: false`, if it was published): the item then begins in the first stage, and whoever may
  moves it from there. A published item needs `stage` in its file,
  since only a move publishes it.
- A file without these, such as one an older version wrote, leaves what the item has of them, and
  names it under `left`.
- **Creation dates.** `created` (RFC 3339, `2024-03-01T09:30:00Z`, not in the future) is when
  the item was made. An import gives it to an item it **creates**, which needs the permission
  `content.set_dates` (the plan names `created` among the changes, and the item's first revision
  says the date was set). An item the site already has keeps its date; a file that says another
  is named under `left`. A file without `created` makes the item now.
- **Export into a directory** creates it if needed and replaces the content files there: each
  file is written to a temporary file beside it and renamed into place, then the files of the
  layout that this export does not write again are removed — so an export cut short leaves the
  old files, never a directory missing some (and perhaps a hidden `.….tmp` file, which an export an
  hour or more later removes). Nothing else in the directory is touched (notes, a
  `.git` directory, any file not shaped like a content file). An item an import could not read back as the same file (over 1 MiB as a file, say)
  is refused, by name, and nothing is written; so is a site whose files together are over
  64 MiB, the most an import reads.
- **Import** checks every file first — its place, its front matter (unknown fields, a name twice,
  anchors and aliases, and numbers like `.inf` refused), the item it names, every value through
  the same checks as the content form and `corlith content create`/`update`, every reference
  (also one naming an item the same import creates) — and writes nothing if any file fails; the
  errors name the file and the field. Then it creates or updates each item by its key, one save at
  a time, as the operator through the command line, so each save is a revision naming
  `content.import`; a save refused part way (something changed meanwhile, a required value is
  missing) stops the import, names its file, and leaves the earlier ones made; run it again once
  that is put right, and it goes on from there. The run is recorded when it starts and when it
  ends, the second record naming every revision written. **A file changes only what it gives**: a
  field it does not give, or marks
  `kept`, is left as it is; to empty a field, give it empty under `values` (`rating: null`; for the body, `body: null`
  and no text — a file that merely has no text leaves the body as it is). **Taking a value out of
  a file does not take it off the site**: the item is reported with what it holds that its file
  does not give (`unchanged; left as it is, not in the file: fields.notice`), so look for those
  lines when you meant to remove something. The dry run names each field that would be emptied,
  and the text format of every formatted text that would be written, new or changed
  (`fields.body (format basic)`, `fields.body (format plain → basic)`; in a list with several
  formats each text by its place, `fields.notes (format 1: plain → full, 2: basic)`) — an import uses your
  authority, every text format included, for whatever the files' authors wrote, so read the dry
  run of files others changed. It ends with a digest; `corlith content import ./content --expect
  <digest>` then does exactly what you read, or, if a file or an item changed since, nothing.
  Importing an export onto its own site changes nothing; importing the same files again changes
  nothing and writes no revision. An import never deletes, never changes a key (a key that was
  retired is refused) and never takes an item down: a file saying `published: false` for a
  published item is refused (`corlith content unpublish` does that). An item of a type with review
  stages is published only by the moves to the `stage` its file names. A menu must exist (it is
  configuration); its links are added or changed by key, and links the file does not name are
  kept. Files outside `content/`, `term/` and `menu/` — a README, a licence, documentation — are
  not read; inside those directories, a file not shaped like a content file is refused.
- **Prune** deletes the items and terms that have a key but no file, among the types the manifest
  lists — each with what deleting it removes besides (its translations, items whose references to
  it delete them too), listed and counted — and the links of each menu whose file is there that the
  file does not have (a menu without its file is left as it is). An item that stays but refers to a
  deleted one loses that reference (a new revision of it), and is listed. Run it with `--dry-run`
  first: it lists what would go and what would be changed, how many, and a digest of exactly that
  set. A real run needs `--yes` and `--expect` with that digest, and is refused if the set changed
  since — even to another set of the same size, or a link pointed elsewhere. Each deletion is
  checked against the list again as it is made: should something change during the run, it stops
  there, says how many items it had deleted, and deletes nothing you did not see. The menu links go
  first: a run that stops at an item has already removed them, and says so; run it again, with
  `--dry-run` first, to finish. It is refused too if the directory has no item file at all, or if a type the manifest lists has
  keyed items and no file (an empty or wrong directory would delete everything). Each deletion is
  in the audit log.
- **Safety.** Only the site's operator, on the command line, can use these commands: the tools
  are not offered on the web API or to agents, and they refuse anyone but the operator (the
  permission `content.files` is restricted, but an administrator holds every permission, so it is
  not the guard). A link — a symbolic link, or on Windows a junction — anywhere in the directory is
  refused, and on Unix so is a file with a second name (a hard link); a file over 1 MiB, more than
  10,000 files or 64 MiB in all are refused. File contents are data: nothing in a file is run or
  followed.

## The audit log

**Audit log** (`/admin/audit`, needs `audit.view`) records every change of authority, newest
first: accounts, credentials, roles, permissions, configuration imports, plugin trust and
consent, content structure, and the jobs, cache and mail actions an administrator takes.

Each entry shows:

- when it happened and what the action was (for example `user.`, `role.`, `config.`,
  `plugin.`, `subtype.`, `job.`, `cache.` and `mail.` families),
- who did it (a person, the command-line operator, the system, a plugin, or someone using a
  sign-up or reset link),
- where it came from: the admin, the command line, a configuration import, the system,
  self-service or a plugin,
- the target and a summary, the client address and a short digest of the session (never the
  session itself).

You can filter by action family and source, and search by actor or target.

The log is append-only in the database, and it is a hash chain. The page shows whether the
chain is intact. If it is not, the page says why. Someone with command-line access can run
`corlith audit verify` to check it too.

## Operational events

**Events** (`/admin/events`, needs the restricted `events.view`) lists what operators should
know about, newest first: warnings and errors the site logged, jobs that failed (and will be
retried) or failed for good, mail that could not be delivered, plugins suspended after repeated
faults, and sign-in attempts that were throttled (with the client's network, never the address
or the name tried). Filter by severity, source, time (the last hour, day, week or month) and
text; open an event for its details.

Messages can come from plugins and visitors, so they are stored cleaned: passwords, tokens,
keys, session ids, a URL's password and mail addresses are replaced, and invisible characters
removed. A flood of one kind of event is held back (at most 30 a minute each; one summary says
how many were held), errors have a budget of their own, and events are kept for 30 days, at
most 10 000 per source, so a flood from one place never pushes out the others. Visitors can
make some kinds of event appear in large numbers: use the events page to run the site, and the
audit log as the security record.

Changes of who may do what are not events: they are in [the audit log](#the-audit-log), which
the events page links to.

## Sign-up and password reset

Two settings control how people get accounts. They are set by whoever runs the server, in
`[accounts]`; see the [self-hosting guide](self-hosting.md#accounts).

- **Sign-up** (`accounts.registration`) is **closed** by default. When it is `open`, the login
  page has a **Create an account** link. A visitor enters an email address and is mailed a link.
  On the page it opens they choose a username and a password, and may tick a box to receive
  product updates and security updates (off unless they tick it). Nobody can claim an address
  they cannot read mail for, or ask for update emails to it. The answer to the sign-up form is
  the same whether or not the address already has an account. The choice about update emails is
  stored with its time, and each account can change it at
  [its own address page](#your-own-email-address). Those emails are not sent yet.
- **Password reset** (`accounts.password_reset`) is **on** by default. A **Forgot your
  password?** link asks for an email address and mails a link to choose a new password.
  Resetting a password ends every session of the account, and the owner is mailed a notice that
  the password was changed. Administrators changing a password also trigger that notice.

Both need the server to send mail. If mail is only logged (the default `log` transport), the
pages do not exist and the login page shows no links.

Sign-ups that have not confirmed their address appear in **People** with the status
**pending**. A pending account has no roles, cannot sign in, and cannot be given roles. You can
**delete** it, or **resend** the link to the stored address (the old link stops working). Pending
sign-ups are removed automatically when their link has expired, and at the latest three days
after they were created. This also happens while sign-up is closed.

Links are single-use, and are tried only a limited number of times. A link that is invalid,
expired or used shows one message that does not say which.

### Where you are signed in

**Sign-in security** (`/account/security`, or behind your name in the administration) also lists where
else your account is signed in: when that sign-in was, and when it runs out if it is not used. Choose
one, or all of them, and enter your password (and a code if you use two-step sign-in) to sign out
there. The links to previews that were made in a session you end stop working with it. Signing in
again in the same browser begins a new session: links made before that do not end with it, but this
page lists them, and you can withdraw them there. Signing out everywhere else also ends your API tokens
and all the links to previews you made. You stay signed in where you are, and get a mail about it.

### Your own email address

Everybody who can sign in finds **Your email address** at `/account/address`, wherever the site sends
mail. The way there is under **Your account** on the site, and on **Sign-in security** in the
administration.

- **Confirm the address you have.** An address that an administrator gave or changed is *not
  confirmed*. Press **Send me the link**, and open the link in the message.
- **Change your address.** Enter the new one with your current password, and a code if you use two-step
  sign-in. The site mails a link to the new address. Nothing changes until you open that link and press
  **Confirm the address**: until then the old address stays in use. Afterwards the old address gets a
  mail that says it was changed, you stay signed in where you are and are signed out everywhere else,
  and your API tokens end.

- **Update emails.** Tick or clear **Email me product updates and security updates**, and press **Save**.
  To ask for them, your address must be confirmed. Those emails are not sent yet.

Open the link while you are signed in to the account that asked for it. It works once, for 24 hours. It
ends sooner when you ask for another one, or when your password, address, status or roles change.

The page does not tell whether another account has the address you enter. If one has it, its owner gets a
mail that somebody asked for it, and you get none.

If no message comes, wait an hour before you ask again: only a few are sent in an hour. For the address
you have, only your own requests count. For a new address the requests of other accounts for it count too.

## The Mail page

**Mail** (`/admin/mail`, needs `mail.administer`) shows how the site sends mail. It never shows
a password.

- **Transport.** `smtp` with its host, port and security mode, or `log`. The page says whether
  mail is configured. With `log`, nothing is sent and sign-up and reset are off.
- **Accounts.** Whether sign-up and password reset are on.
- **Queue.** How many mail jobs are pending, running and dead. Dead jobs link to the Jobs page,
  where an administrator with `jobs.administer` can retry them.
- **Other senders.** Addresses packages may send from beside the site's own. Add one, and a link
  goes there; the address counts once whoever reads its mail has opened it, within three days, and
  said yes. The mail records of its domain (SPF, DKIM) must allow the site's mail server to send
  for it. Corlith cannot check that: without them messages may be refused or taken for spam, and
  nobody is told. Removing one stops it at once, except for messages that already wait. If the
  personal data of whoever has the address is erased, those go out from the site's own address.
  Each step is audited.
- **Suppression list.** Addresses that no mail is sent to, with the reason (`bounce`,
  `complaint` or `manual`) and the date. You can add an address and remove one. Each change is
  audited. Corlith does not read bounce reports itself, so the list holds what someone added.

To change the transport, host or sender, ask whoever runs the server; those are settings, not
admin pages.

## Install and review plugins

A plugin is a package that adds behaviour to your site. It runs in a sandbox. It has no access
to your server, files or network except what you explicitly grant. The **Plugins** page
(`/admin/plugins`, needs `plugin.administer`) lists them.

### Trust

A package carries a signature from its publisher. Your site installs a package only if it is
signed by a key the site operator has trusted (`plugins.trusted_keys`), or by the key that comes with
Corlith. The Plugins page lists the trusted keys and says which one came with Corlith and how to leave
it out (`plugins.trust_official_publisher`). A package signed by an
unknown key, or not signed, is refused. This cannot be turned off on a production site.

Once a plugin is installed, its publisher's key is **pinned** to it. A later version signed by a
different key is not trusted automatically; it waits for your review.

### Find and install

**Plugins > Browse plugins** shows the plugins your site can install. The first time, it says whom your
server will ask for the list and what they learn from it; nothing is fetched before you press **Show the
plugins**. Then search, choose a category, or sort. A plugin's page says what it does, what it asks for,
what it cannot do, which other plugins it needs or works with, and whether it works with your version of
Corlith.

Press **Install** to fetch it. You then see what it asks for and enable it. A new plugin starts
**disabled**, with nothing granted: fetching it does not run it.

You can also upload a package file on the Plugins page.

If something is wrong with the list, the page says so and keeps showing the last good one:

- **No new list:** the other server did not answer, or sent a list your site does not trust. If that goes
  on, tell whoever runs your server.
- **This list is old:** nobody has renewed it for more than 60 days. Newer versions may be held back.

### Review and enable

Choose to enable it. A dialog lists exactly what the plugin asks for:

- the **capabilities** it wants (for example reading or writing a content type, keeping its own
  stored data, reading configuration, or fetching from named web hosts),
- the **hooks** it listens to,
- its **routes** and the **permissions** it declares,
- the settings it needs,
- the publisher, and the contents of its software bill of materials,
- a note if the publisher key changed.

You must grant everything it asks for, or not enable it. You cannot grant less, because it
could not start. You cannot grant more than it asked for.

To enable it you enter your password. The dialog also carries a digest of the exact package
you reviewed. If the package changes between your review and your click, the action is refused.

If enabling a plugin would remove a restriction that an earlier version of it supplied (a plugin
that restricts who can see or change content), the dialog says "This change removes these
restrictions" and asks you to tick each one. Only a full administrator can do that.

You can grant only capabilities whose matching permissions you hold. Reading and writing a
content type match the view, create, edit and delete permissions of that type. Anything else is
for administrators only.

### Updates

When a newer version of an installed plugin is in the list, the Plugins page and the dashboard say so,
for example "2 updates, 1 of them for security". Open the plugin and press **Get version …** to fetch it.
What happens next is in the section below: nothing is fetched or installed by itself.

Your site looks for new versions when somebody presses **Look again** on Browse, and once a day if you say
yes to that there. A version that its publisher took back is named with the reason. A plugin that is not in
the list keeps running; Browse names it under **Only installed plugins**.

### Upgrades: staging, soak period and probation

A new version of an installed plugin is handled in one of three ways.

1. **Needs review.** If the new version asks for more than before, declares new hooks, routes
   or permissions, cannot start, or is signed by a different key, it is **staged**. The running
   version keeps running. The plugin's card shows the staged update with **Review update**
   and **Discard update**. Review it like a new plugin, then approve (with your password) or
   discard it.
2. **Security-critical plugins.** A plugin that supplies access, query restriction, validation
   or deletion checks is **security-critical**, because a bad update changes who can see or
   change content. By default (`plugins.install_gate = "stage_security_critical"`) its upgrades
   are always staged for your approval, even when they ask for nothing new.
3. **Everything else activates by itself**, but only after a **soak period**. By default a
   release must be at least 24 hours old before it replaces the running version on its own.
   While it waits, the card shows "Waiting to soak until ...". The wait gives the publisher
   and others time to notice a stolen key or a bad release and revoke the key before it reaches
   your site. You can approve a waiting update early. Rejecting a release, or staging it for
   review for any other reason, resets its wait.

A version that has just been activated is on **probation** for a short time, about ten minutes
by default. If it crashes or times out repeatedly during that time, Corlith rolls it back to the
version it replaced. The failed version is staged for review. The card shows "Rolled back
automatically" with the reason, and the audit log records it.

You can also move between installed versions yourself with the version list: **activate** one,
or **roll back** to the one before. A version that needs review stays off until you enable it
again. The list shows what switching would remove.

### Disable and uninstall

**Disable** stops a plugin and removes its hooks and permissions, but keeps its grants.
**Uninstall** deletes the plugin, all its versions, its stored data, its settings and every
role's grants of its permissions. A plugin you cannot disable because other plugins depend on it
says so.

For a **security-critical** plugin, disabling or uninstalling removes protection, so you must
confirm each restriction that goes away, enter your password, and be a full administrator. The
confirmation is tied to the version you were shown. If the plugin was upgraded since, you are
asked again.

### When a publisher key is revoked

If a publisher's key is stolen or the publisher is no longer trusted, an administrator can
**revoke** it (full authority, password required, with a reason). This is permanent.
Everything signed with that key stops, and nothing it signed installs or runs again.

A **security-critical** plugin signed with a revoked key is **held**. It stays installed and its
restrictions keep denying, so a plugin that guarded content does not simply vanish and open that
content to everybody. You then choose:

- **Disable or uninstall** it, confirming each restriction that goes away.
- **Recover** an earlier installed version of it, despite the revoked key. You must name the
  version and its recorded contents digest, tick each restriction the older version would
  remove, give a reason, and enter your password. The decision is an exemption for exactly those
  contents. It is audited.

### Ledger warnings

The Plugins page may warn that the publisher ledger is **not authenticated**, or that a ledger
key is **waiting to be adopted** or that the ledger was **tampered with**. These are things
the person who runs the server must resolve; see
[Authenticate the plugin ledger](self-hosting.md#authenticate-the-plugin-ledger). Plugins that
depend on the ledger are held until then.

### Plugin pages

A plugin can add pages. They are shown marked as third-party content. A plugin page cannot show
a form with a password, token or card-number field.

Some plugins have pages for each signed-in person, such as their tickets or their courses. People
find them under **Your account** (`/account`), which public pages show beside **Log out**. Their
[sign-in security](#two-step-sign-in) is there too, and [their email address](#your-own-email-address)
where the site sends mail. The address `/account` is the site's own: no page can have it.

For writing plugins, see [docs/plugins/authoring.md](../plugins/authoring.md).

## The assistant

If the server has a model configured, **Assistant** (`/admin/assistant`, needs `assistant.use`)
lets you describe a plugin in plain language and get a draft. It never installs or enables
anything. A draft still goes through the same review, consent and signing rules as any other
plugin. It sends your instructions to the configured model provider, which may cost money.
Without a model configured, the page says the assistant is not configured. See
[agents.md](agents.md).

## Jobs and caches

- **Jobs** (`/admin/jobs`, needs `jobs.administer`) shows background jobs by state and queue,
  and the schedules. You can retry a dead or cancelled job, cancel a pending or running one,
  and delete finished jobs. Choose a job's type to see its own page: its times, and why each failed
  attempt failed. Payloads are never shown. You can also pause a queue, for example `packages` while
  you find out what a plugin does, and resume it. The page says what waits meanwhile; mail cannot be
  paused. See [Pausing a queue](self-hosting.md#pausing-a-queue).
- **Caches** (`/admin/caches`, needs `cache.administer`) shows what the page cache did and lets
  you clear every cache on every server. The site is slower until it warms up again.

## The dashboard

The **Dashboard** (`/admin`) shows counts of content, people and plugins, recent content you may
see, and **warnings**: things the running site found unsafe, such as requests that arrive
through a reverse proxy nobody configured, or a plugin ledger that is not authenticated.
Warnings are one sentence each and are normally empty. If you see one, tell whoever runs the
server; the [self-hosting guide](self-hosting.md#start-up-checks-in-production) explains them.

## Films of YouTube and Vimeo

Plugins may show films of these services. Until you allow a service they are links. Under **Media**,
"Films of outside services", allow each one you want to play on your pages. A visitor's browser
contacts the service only after they press play, and the page says so beside the button. The service
then learns the visitor's address and that the film is on your site: name it in your privacy notice.
