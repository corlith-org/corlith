# Sixty-sixth security review: the fixes of account cards

2026-12-23. Independent verification of the fixes of the sixty-fifth review (BF1 to BF11).

This is an agent review. It does not replace the required human review of these security-critical changes.

## Scope and commit

- Commit: `8968ea4` ("Merge the fixes of the sixty-fifth review: account cards"), judged as the difference to its first parent: 36 files, about 2,300 lines added.
- Read: the changed parts of the kernel (`cards.rs`, `media.rs`, `api/handlers.rs`, `display.rs`), the media crate's serving code, the admin crate (`cards.rs`, `media.rs`, `content.rs`, `people.rs`), the new and changed tests, the browser test, the changed documents and the builder's status table.
- I did not write the fixes. Nothing was fixed, committed or pushed. The sources are back at the commit, and the build directory and scratch files are deleted. I started no server and no container.

How it was tried:

- **The builder's tests, unmodified tree, four databases** (SQLite, PostgreSQL, MySQL, MariaDB): kernel `cards` (26) and `card_translations` (8), admin `sixty_fifth_review` (8). All pass on each.
- **Neighbouring tests, four databases**: kernel `file_uses` (81) and `media` (14), admin `cards` (6), `media` (10), `people` (5). All pass on each. These ran on a build with my guard switches compiled in and unset, not on the untouched tree.
- **Guards removed one at a time**: 22, each behind a switch so that one build served all, on SQLite only.
- **Probes of my own** (four temporary tests, since deleted), on SQLite only: display names; the plain rendition address for files with no card; consent, turning off and blocking; attaching someone else's portrait.
- **Not run**: the browser test, the frontend unit tests, lint and type check. BF6 and the form's notices are judged by reading only.

## Verdict: go with conditions

Each fix cures its finding. A portrait uploaded after this change is seen through a card by exactly those who may see its field now, at the file's address, its rendition addresses and the web API. Nothing found is above Low. Every one of the 22 guards I removed fails a test.

Conditions:

1. Enter BG1 to BG5 as open items, or fix them.
2. Qualify the sentence "stops answering at once" in the guide (BG3).
3. Have the browser test and the frontend unit tests confirmed by someone other than their author, or by CI, since I did not run them.

## BF1 to BF11

| Finding | Judgement | Verified how |
|---|---|---|
| BF1, a portrait's file is public whatever the card is | Cured for new uploads. Public portraits from before stay public (recorded in the ROADMAP, said by the form and the guide). | Ran on four databases: 404 at all three addresses after narrowing, turning off, blocking and deleting; 404 to a browser that kept the entity tag; every 200 is `private, no-store`. My probes: consent holds for the file (BG-free, see answers); a blocked account's own session gets 404. Guards removed: the field among those seen, the unsigned rendition's check, the card's right counted as the file's own, the page signing, the web API signing, no public file on a card or a translation. Each fails a test. |
| BF2, guards without a test | Cured for the sample. | 22 guards removed once each (list below); every one fails at least one test. The second lines the builder marks as untested were not removed again. |
| BF3, no portrait upload without `admin.access` | Cured. | Ran: the builder's test on four databases. Removed: `cards.edit_own` on the upload, the fixed private visibility, the unsigned answer; each fails `bf3_a_card_upload_opens_nothing_else`. |
| BF4, a private portrait shown to nobody | Cured, by the same branch as BF1. | Ran: a visitor gets 200 for a private portrait on a public card with a public portrait field. |
| BF5, the `administrators` audience has no way in | Cured. | Ran: the builder's test. Removed: the reach check in `getMe`; fails `bf5_readers_of_a_card_find_it`. Read: the people list asks `admin.access` and `user.view` before the card column is built. |
| BF6, the browser test cannot run twice | Cured by reading only. | Read: each test sets the settings it needs, uses its own account and restores the settings afterwards. Not run by me. |
| BF7, display names | Cured as reported; two residues (BG1, BG2). | Ran: the builder's test; my probe of 33 names. Removed: the check on a card, on a translation, and the rule that a shown card is always checked; each fails a test. |
| BF8, BF10 | Owner decisions, recorded. | Read: both are in the ROADMAP with a recommendation. Nothing built, as stated. |
| BF9, earlier revisions | Said, not changed. | Read: the form and the guide name the four kept versions; the proposal is in the ROADMAP. Ran: an earlier revision's portrait answers 404 to a visitor. |
| BF11, documents and `/admin/content/card` | Done, with the remarks in BG5. | Removed: the 404 for the closed type; fails `bf2_the_card_pages_hold_their_own_permission_checks`. The J8 lines are merged. |

Guards removed, each with a failing test: the field among those a viewer reaches; a translation's file only while the field is per-language; only in an enabled language; the account's own reach only while active; the unsigned rendition asks who may see the file; the unsigned rendition refused for a public file; `getFile` unsigned for a card's right; the card page unsigned; a preview's file list without card-only files; no new public file on a card; the same on a translation; the name check on a card; the check of an old name shown again; the name check on a translation; `getMe` names the card only to a credential that reaches it; a card's right not counted as the file's own; the own upload always private; `cards.edit_own` on the own upload; nothing signed in the own upload's answer; the 404 of the content list for cards; the form asking for a private upload; `user.administer` on someone's card form.

## The questions

**1. Who can still fetch a portrait afterwards, and is anything cached?**

- Through the card: nobody, at once. This holds for the file, its renditions and the web API, for translations (builder's test and two guards) and for earlier revisions (builder's test).
- Still, by design and documented: the uploader while it holds `media.upload`, holders of `media.administer`, and viewers of a content item that shows the same file.
- Still, and understated in the guide: anyone holding a rendition address that was signed for the uploader, for up to an hour (BG3).
- Still, and recorded: every public portrait uploaded before the fix.
- Caches: file and rendition answers are `private, no-store`; web API answers are `no-store`. Card pages are cached for anonymous visitors only and hold plain addresses, so a kept page shows a picture that no longer loads.
- Someone else's portrait cannot be attached to one's own card to keep it alive: the save answers "references a file that belongs to someone else" (ran).

**2. The plain rendition address and the own upload address.**

- The plain rendition address follows the same decision as the file itself. For a private file with no card: its owner 200, another uploader 404, a visitor 404. Shown by an unpublished article: 404 to both. Shown by a published article: 200, `private, no-store`. A public file: 404. An unknown rendition or file: 404. A forged signature: 403. It opens nothing new.
- The own upload address stores a private file of the caller, under the usual limits and audit, and opens no library page (ran in the builder's test). One real change: a holder of `media.upload` without the admin area can now store files at all, since the web API has no upload. Unattached files are collected after the grace period.

**3. Names.** See BG1 for legitimate names refused and BG2 for what still gets through.

**4. Guards.** None of the 22 I sampled can be removed without a test failing.

**5. Documents and the Phase 2 line.**

- The documents match what I saw, except for the points in BG3 and BG5.
- **Yes, tick "Users as fieldable entities"**, in the project's sense (written and verified by agents, the human review still due), under the three conditions of the verdict. The line's sentence "Its fixes are written and await independent verification" should then name this review and say that the browser test and the frontend tests were not run independently.

## New findings

### BG1 — Names some people write are refused (Low; demonstrated)

Refused as a display name, each with the "cannot be seen" message:

- Mongolian script with a free variation selector (U+180B) or the vowel separator (U+180E).
- A kanji with an ideographic variation selector (U+E0100) or a standardized one (U+FE00), which some Japanese family names need.
- A subdivision flag emoji (tag characters after U+1F3F4).
- Hebrew with a right-to-left mark (U+200F).

**Scenario.** An account whose name is written with a variant kanji cannot save its card under that name and is told the name holds an unseen character.

**Suggested fix.** Allow variation selectors directly after a base character, U+180E between Mongolian letters, and a tag sequence only after U+1F3F4 and closed by U+E007F. Keep refusing the direction controls.

### BG2 — Names that still cannot be told apart by eye, or barely seen (Low; demonstrated)

Accepted:

- "Ada" followed by a joiner (U+200D) or an emoji selector (U+FE0F): looks exactly like "Ada" and is a different name.
- A single combining mark alone as the whole name.
- "Ada" with 60 stacked combining marks, which draws over neighbouring lines of a list or byline.
- Another account's username, "Site Administrator", a look-alike letter from another script, an unassigned code point. These are the owner's J5 and are recorded.

**Scenario.** The test states the aim "cannot be told from another by eye because of characters nobody sees"; a trailing joiner meets the rule and defeats the aim. Today this adds little, since two cards may carry the same name anyway; it will matter as soon as uniqueness is decided.

**Suggested fix.** Allow a joiner only between two letters or emoji, and an emoji selector only after a character that takes one. Cap combining marks per base character. Require at least one character that is not a mark.

### BG3 — An address signed for the uploader outlasts the card for up to an hour (Info to Low; demonstrated)

The account that uploaded its portrait gets signed rendition addresses from `getFile` (and from the library, if it has the admin area), valid for an hour and answering anyone.

**Seen.** After the card was turned off, the plain addresses gave a visitor 404 and the signed one 200. After the account was blocked, the signed one still gave 200.

**Scenario.** An account shares the signed address of an abusive portrait; an administrator blocks the account; the link keeps serving the picture for the rest of the hour.

**Why it is small.** The uploader could host the picture elsewhere just as well, and ARCHITECTURE names the signed library address. But the guide says the address "stops answering at once", and the own upload's answer withholds signed addresses that `getFile` then hands to the same account.

**Suggested fix.** Describe a file with unsigned addresses whenever a card field shows it, to its uploader too. Or say the hour in the guide and name `getFile` in ARCHITECTURE.

### BG4 — The name of the uploaded file travels with the portrait (Info; demonstrated)

A visitor is given the upload's original file name in the card page's props, in `getFile` and in the download header. The upload time comes with it.

**Scenario.** A card under a pen name shows a portrait uploaded as `firstname-lastname.jpg`.

**Note.** This is how every file is described. It weighs more on cards, which exist to keep usernames away from visitors. Embedded picture metadata is stripped at upload (read).

**Suggested fix.** Store a neutral name for files taken at the card's upload address, or leave the name out for viewers who see the file only through a card.

### BG5 — Documents (Info; read against what was seen)

- A display name stored before the rule stays on a card that is on until its next save. The status table says so; the ROADMAP and the guide do not, unlike the public portraits.
- The guide says the uploader still sees the picture "in the media library". An uploader outside the admin area cannot open the library (403, builder's test); it sees the file at its address.
- ARCHITECTURE names only the library as a source of signed addresses; `getFile` and a content page that shows the same file are sources too.
- `y1_a_portrait_no_kept_card_revision_names_is_collected` now uses private files and asserts that the file is served to its owner where it asserted "to anyone". That follows from the fix and the test's subject is collection, but it is a changed assertion in an existing test and is noted under rule 4.

## Not checked

- The browser test and every frontend test, lint and type check. BF6, the form's notice about public files and the card column's markup are judged by reading.
- `clippy`, `fmt`, the whole workspace suite, Linux, the container stacks.
- Guard removal and my probes on any database but SQLite.
- Guards beyond the 22 sampled, and the second lines the builder reports as removable without a failure.
- Field removal from the card subtype, and translations over HTTP, by probes of my own: I relied on the builder's tests and on the guards that fail them.
- Several server instances. The decision reads accounts, links and consent on every request; the card settings come from the shared cache, as for pages.
- Renditions of files that are not pictures, and the cost of making renditions on request (only configured ones are made, each once; read).
- Proxy and browser caches beyond the headers given. Timing differences between an unknown file and a hidden one.
- The collection job as scheduled, and public portraits from before the fix (read, not run).
- The neighbouring test files on the untouched tree: they ran with my switches compiled in and unset.

Findings by reading only: BF6, BF8 to BF10, and BG5.

## Status of the fixes (2026-12-23)

Written by the author of the fixes, awaiting independent verification. The tests are in `crates/corlith-kernel/src/cards/name.rs` (names, a table of accepted and refused ones), `crates/corlith-admin/tests/sixty_sixth_review.rs` (files, through HTTP) and `crates/corlith-media/tests/files.rs`. The three tests through HTTP failed on the reviewed code, and so did the table of names.

| Finding | Status | What was done |
|---|---|---|
| BG1 | Fix written, awaiting independent verification | `cards::name::check_name` asks where an unseen character stands. Taken: a variation selector directly after an ideograph, a Mongolian letter, a letter of Khamti, Phags-pa or Manichaean, or an emoji (or in a number on a key); U+180E between two Mongolian letters; the tags of the three region flags Unicode recommends (England, Scotland, Wales), closed, after U+1F3F4 — any other tag flag is drawn as the plain black flag. U+200E, U+200F and U+061C stay refused: they show nothing themselves, so a name with one cannot be told from the name without, and a Hebrew or Arabic name takes its direction from its letters (the card page now asks for that, `dir="auto"`). The character data is that of `icu_properties` (Unicode-3.0 licence), which was in the build already. |
| BG2 | Fix written, awaiting independent verification | U+200D between two emoji (after a look or a skin, too), after a virama (at the end as well: Malayalam), before one (Bengali), and after an Arabic letter that joins on where nothing joins it (Persian initials); U+200C between two letters of a script that joins (Persian), between a virama and a letter, and before a Khmer register shifter. Nowhere else. At most six marks on one character (Burmese takes five, a Tibetan stack six), and at least one character that is no mark. What may still show nothing in its place is in the ROADMAP. |
| BG3 | Fix written, awaiting independent verification | While a card's field shows a private file, nothing signed is given out for it to anyone: `getFile`, the library, the file's page, an upload's answer and the pages of items ask with one query for all their files (`MediaService::views`). An address signed earlier is held to the same check as the file while a card shows it, so it stops with the card. Left, and said in the guide and ARCHITECTURE: an address signed while no card showed the file, once the file has left the card again, for the rest of its hour. |
| BG4 | Fix written, awaiting independent verification | A file taken at the card's own upload address is stored as `file.<extension>`; the audit record has no other name either. Whoever sees a file only through a card gets a neutral name (page, `getFile`, download header), `created_at: null` and no `Last-Modified`. The file's id still holds its time (ROADMAP). |
| BG5 | Done | The guide and the ROADMAP say that an older display name stays until the next save; the guide says where an uploader outside the admin area sees the picture; ARCHITECTURE names every source of signed addresses. The changed assertion in `y1_a_portrait_no_kept_card_revision_names_is_collected` stands as noted. |

### Each guard removed once (SQLite)

Each of these makes a test fail when it is removed alone.

- Names, 30 changes in `name.rs`: control characters; the place of unseen characters as a whole; the most marks; a selector or joiner does not end a stack; a name of marks only, spacing marks included; a flag closed, of the three, after a black flag; the digit of a key; an emoji before its selector; the dotted letters; ideographs before their selectors; Mongolian letters before theirs; the separator's letter before, letter after, and selector between; for emoji the next one, the kind of joiner, and the look and skin between; the letter after a virama, the virama before a joiner and after it; the Khmer sign; for scripts that join: the letter that joins on, nothing joined after it, a letter after U+200C, one script, a script that joins, and the marks looked through.
- Files, 21 changes: nothing signed in `getFile`, the library, the file's page, an item's page and the answer to a repeated upload; the two functions behind them; one query for a page of files; an address signed before, for the file and for a rendition; the neutral name at the card's upload and in its answer, on the page and in the headers of the file and of a rendition; the time left out in the same places; the rows that count as showing a file, by kind and by type.

### Tests the reviewer did not run

Run by the author of these fixes, who did not write them: with the fixes in, all frontend unit tests (114 files, 1,222 tests), lint and type check pass; `frontend/e2e/cards.spec.ts` passes twice in a row against one site (2 tests each time; Chromium, a debug build of the server in production mode, SQLite, without the render service). On the reviewed code itself the unit tests, lint and type check passed as well; the browser test was run with the fixes only. Three of the frontend's tests ask for more since the fixes: the browser test, that a visitor's download is not named after the upload; the file input's, that the uploader is told the name it chose; the card page's, that a name gives its own direction.
