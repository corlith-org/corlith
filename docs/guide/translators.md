# Translators guide

This guide is for people who translate a site's content in the admin. It describes what
Corlith does today; the [roadmap](../ROADMAP.md) lists what is planned.

## What a translation is

An item (an article, a page, a term) is written once in its **original language**. A
**translation** is the same item in another language: its own title, its own published state
and its own values for the fields that are **translated per language**. Every other field is
**shared**: it has one value for every language, kept on the original. A photo of a building or
a product code is usually shared; a body text or a caption usually differs per language.

You never change a shared field from a translation. The form for a translation offers the
per-language fields only, and the server refuses a shared value sent another way. To change a
shared value, edit the original (which needs the right to edit it).

## Who may translate

A site builder gives you two permissions on the People › Permissions page:

- **"Content type: translate any"** (or **"translate own"**, for items you own) for each
  content type or term set you translate, and
- **"Translate into Language"** for each language you translate into.

Both are needed. With them you may add, change and delete translations of those items into
those languages, and see unpublished translations into your languages. Anyone who may edit the
original may translate it into every language.

What a translation holds is checked exactly as any other save. You need the text formats you
write in, a file you attach to a per-language image field must be one you may attach (your
own upload, with the upload permission), and fields hidden from you are neither shown nor
taken from your form.

## Translating an item

1. Open the item in **Content** and choose **Translations** (on its edit form), or go to
   `/admin/content/content/<id>/translations`.
2. The overview lists every configured language: the original, the translations you may see
   (with their published state, the language they were translated from, and **outdated** when
   the original changed since), and **Add** where you may add one.
3. **Add** opens the content form in that language (right to left for a right-to-left
   language), filled with the original's per-language values to translate. Save it; it is a new
   translation, unpublished unless you tick **Published**.
4. **Edit** a translation from the overview. When the original's title or per-language values
   changed since the translation was saved, it is marked **outdated**; saving it marks it current
   again, unless you tick **Keep it marked as outdated**.
5. **Delete** removes one translation; the original and the other translations stay. Deleting
   the original deletes all of its translations with it.

A translation keeps its own revisions, and a saved translation has working copies (autosave),
a live preview (in its language, with the original's shared values) and scheduled publishing
like any item. A translation that has not been saved yet has none of them.

## Addresses

Each language has a URL prefix (`/fr/…`); the site language usually has none. A translation
may have its own alias, entered in its form (`/fr/bonjour` for the alias `/bonjour`); without
one, the original's alias is used under the language's prefix. A translation's alias is shown
— in links, the language switcher, the sitemap — and answers only for people who may see that
translation: while it is unpublished, visitors are given the original's address in your
language, and its own alias is an unknown page to them. The item's address without a
prefix shows the original (or, for visitors of another language, see below).

## What visitors see

A visitor reading in a language sees the item's translation into that language when it is
published (and they may see it). Otherwise they see the first published translation in the
language's fallback order (set by the site builder), and otherwise the original. An unpublished
translation is never shown to visitors, and a published translation of an unpublished original
is shown only in its own language. Pages say in which language they are (`lang`, and `dir` for
right-to-left languages), list the published versions as `hreflang` alternates, and offer a
language switcher.

## The admin in your language

If the site offers several languages and you hold **"Choose the admin's language"**, pick your
language in the admin's top bar. The admin's pages are then shown in that language and its
writing direction, for you only: every text of the admin, its messages after a save, its
validation messages and the names of permissions. Where a language has no wording for a
message yet, the English is shown.

## Translating Corlith's own texts

Corlith's texts live in [Project Fluent](https://projectfluent.org) catalogues, one folder per
language: `crates/corlith-i18n/catalogues/<language>/<scope>/<area>.ftl`, where the scope is
`public` (public and sign-in pages), `admin` or `server` (messages the server writes: saves,
validation, permissions, mail). The English files are the source; a translation has the same
file names and the same message ids. A message looks like this:

```ftl
admin-jobs-deleted = Deleted { $count ->
    [one] { $count } job
   *[other] { $count } jobs
}.
```

- Keep every `{ $variable }` the English uses; move it where your language needs it.
- Use the plural categories of your language (`zero`, `one`, `two`, `few`, `many`, `other`;
  `other` is required and marked `*`).
- Messages are plain text. Markup (`<b>`, `&amp;`) and hidden control characters are refused.
- A translation that is not reviewed by a person starts with
  `### Status: unreviewed machine translation.` (the French catalogue does).
- `cargo test -p corlith-i18n` checks every catalogue, fails on ids English does not have, and
  prints the ids your language has not translated yet. `cargo xtask catalogues` refreshes the
  English catalogue the frontend's tests use.

Numbers, dates and plurals are written the language's way (`Intl` in the browser; a table of
common conventions on the server, for mail).

## Changing the wording on one site

Holders of **"Override the interface's wording"** (granted by administrators only: the wording
of warnings and confirmations matters) find any message under **Interface text**, search by id
or wording, and give it another text in any language. An override uses the same syntax as the
catalogues (placeholders such as `{ $name }`, plurals) but only the placeholders the message
already has, and it cannot refer to other messages. Characters a reader cannot see (directional
marks, joiners) are written out next to an override (`⟨U+200F⟩`) so a reviewer sees them;
bidirectional overrides and other hidden control characters are refused. Overrides are
configuration: they are exported and imported with it, and every change is in the audit log.

To work on many messages in a file, the site's operator exports them and reads the file back:

```sh
corlith translations status
corlith translations export fr french.ftl --which missing
corlith translations import fr french.ftl --dry-run
corlith translations import fr french.ftl
```

Each message stands under its English text, and one that has no wording yet is written as a
comment: remove the `#` and translate it. Only what differs from the installed catalogues is stored, as
overrides; a site holds at most 2000 for each language, so a whole new language belongs in a
catalogue ([above](#translating-corliths-own-texts)), not in an import.
