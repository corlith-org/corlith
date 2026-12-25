# Running a catalogue of plugins

**Plugins > Browse** in the admin shows the plugins of one catalogue. Corlith's own is at
`https://corlith.org/downloads/plugins/index.json`. Anybody can run another: for a company's plugins, for a
network without a way out, or for trying things out. A catalogue is a folder of files that any web
server can serve. There is no program to run and nothing to install on the server.

What a site checks, and why, is in [the design](../design/browse-plugins.md). In short: the list is
signed by the catalogue's key; each package is signed by its publisher's key; and the two are never
the same key. The list can leave a plugin out or describe it badly, but it cannot make a site accept
a package its publisher did not sign.

## What you need

1. **A working key**, which signs the list, and **a reserve**, which says which working keys count:

   ```sh
   corlith plugin keygen --out keys/working
   corlith plugin keygen --out keys/reserve
   ```

   Move `keys/reserve` to another place at once, for example a stick in a drawer: not this computer and not its
   backup. It never signs a list. You need it when the working key changes, and above all after a theft.
2. **Signed packages** (`corlith plugin pack --key`, see
   [Plugin authoring](../plugins/authoring.md#packaging-and-signing)), all in one folder: every
   version that stays on offer.
3. **A page for each plugin**, in this shape:

   ```
   pages/
     catalogue.yml
     forms/page/forms.md
     forms/page/forms.jpg
     forms/page/versions.yml
   ```

`catalogue.yml` names the catalogue, and the publisher keys that must no longer be installed from:

```yaml
name: plugins.example.org
withdrawn_publishers:
  - key: <64 hex digits>
    reason: The key was stolen on 3 March.
```

If others publish plugins in your catalogue, name them there too. Sites show such a plugin as theirs; whether
a site trusts their key is still its own decision:

```yaml
publishers:
  - name: Ada Example
    keys: [<64 hex digits>]
    checked: true            # you know who they are
    plugins: [diary, diary_export]
```

`forms.md` begins with facts between two lines of `---`: `title`, `summary`, `author`, `license` and
`category` (up to three, separated by commas) are required; `keywords`, `alias` (the plugin's page at
your site, from the root), `emblem` (at most 8 KiB), `screenshot` with `screenshot_alt`, and
`pictures` (a list of `file` and `alt`) are not. Pictures are PNG, JPEG or WebP, at most 300 KiB each
and four in all. Below the facts stand paragraphs, then what the plugin does in
groups if there is much to say (`## Build` and a list of points under each), then the sections `# Can`, `# Cannot`, `# Not yet`
and `# Install`. Sites show plain text only, so emphasis and links become words. Of `# Install`, the
steps about uploading and reviewing are left out, since Browse does those. Other sections are left
out, and the command says so.

`versions.yml` says what no package can say of itself. All of it is optional:

```yaml
1.1.0:
  news:
    - Answers can be exported.
  security: true          # closes a known hole
  corlith: ">=0.1.0"      # the Corlith versions it works with
1.0.0:
  withdrawn: Lost entries when two people saved at once.
```

A package cannot say itself which Corlith it needs, so `corlith` is the place for it: a plugin that uses
something Corlith gained in 0.2.0 gets `corlith: ">=0.2.0"`, one that runs on older sites as well the oldest version
it was tried with. Sites with another Corlith are offered the newest version that fits theirs, or are told what the
plugin needs. Without the line a new version is listed for the Corlith whose command makes the list, and newer;
one that is listed already keeps what the list says.

What a plugin asks for, its version, interface, publisher, date and the plugins it needs are read from
the package.

## Making and publishing it

```sh
corlith plugin catalogue build pages --packages packages --out public/plugins --key keys/working/signing.key
corlith plugin catalogue check public/plugins --trust <working key> --reserve <reserve key>
```

Copy the folder to the web server, **`index.json` last**: a site that fetches it meanwhile then finds
every file it names. Files are never changed once published; a changed package needs a new version, and
`build` refuses anything else. Keep your own copy of the folder: the next `build` into it continues its
numbers. Never build from, or renew, what you fetched back from the server: somebody may have changed it
there. The commands refuse a list your keys did not sign.

Serve it by `https` on the usual port, as plain files and without redirects. Sites ask for nothing outside
the folder of `index.json`, so give the folder to the web server itself and not to a site whose visitors
can upload files.

## Keeping it

- **Renew it at least every 60 days**, even without news. Sites show how old the list is, and warn
  after 60 days that somebody may be holding back a newer one:

  ```sh
  corlith plugin catalogue renew public/plugins --key keys/working/signing.key
  ```

  Only its number and date change. It says what it is about to sign and when that was last issued; if
  that is not what you expect, do not publish it. `catalogue check` says how many days are left.
- **Taking a version back:** leave its package where it is and give the reason under `withdrawn` in
  `versions.yml`. Sites that have it are told why, and nobody else is offered it.
- **A security update** (`security: true`) is named as such on every site that needs it. It still
  waits for each site's own release age, unless an administrator approves it.

## Changing the working key

**After a theft, or when the key is lost, always use the reserve.** Nothing else ends a stolen key. These
steps are run from start to end by a test (`the_steps_after_a_theft_bring_every_site_back`).

1. Make a new working key, on a computer you trust:

   ```sh
   corlith plugin keygen --out keys/working-2
   ```

2. Take out the reserve, and work in **your own copy** of the folder:

   ```sh
   corlith plugin catalogue appoint public/plugins --reserve <reserve>/signing.key \
     --key keys/working-2/signing.key --trust <the stolen key's public half>
   ```

   It says how many plugins the list has and when it was last issued, then which keys sign from now on.
   Without a copy of your own, `build` the folder anew first, with `--key keys/working-2/signing.key`.
3. Read it as a site would that knows only the old key:

   ```sh
   corlith plugin catalogue check public/plugins --trust <the stolen key's public half> --reserve <reserve key>
   ```

4. Copy the folder to the web server, `index.json` last. Close the way the thief came in first.
5. Write the number of the reserve's statement, which `appoint` prints, on a note beside the reserve, and put
   both away. From now on `build` and `renew` with `keys/working-2/signing.key`.

Every site that sees this list takes nothing the stolen key signs any more, whatever number the thief used,
and shows your list again. A site the thief can keep from seeing it still believes the old key, so tell people,
and give new sites the new key: in their settings, or for Corlith's own list in a release (below).

**A planned change** is the same, in two steps, so that nothing stops in between: first appoint both keys
(`--key old --key new`), and when the new one has proven itself, appoint it alone.

**The number of the statement.** Sites follow only a higher one than they know. `appoint` takes the time in
seconds, and always more than the last number in your folder.

- Without your folder, compare the new number with your note. If the note's is higher, because a clock was
  wrong once, set this computer's clock past it for the one command.
- Never make two statements with one number, for example from two copies of the folder: each site keeps the one
  it met first, and refuses lists made under the other. A statement with a higher number ends that.

If the reserve is lost, make a new one before you need it, and give it to the sites the same way as a new
key. If the reserve is stolen, only new settings, or a release, help.

**A publisher's key** is changed as before, plugin by plugin (`plugin pack --rotation`).

## A site that uses it

```toml
[plugins]
trusted_keys = ["<publisher key>"]

[plugins.catalogue]
address = "https://plugins.example.org/plugins/index.json"
keys = ["<working key>"]
reserve = ["<reserve key>"]
```

Set both: without `reserve`, a site takes no list any more once the working key was changed, until somebody
changes `keys`.

The address may be a folder of the site's own server instead (`/srv/plugins`), which must then hold
`index.json` and the files beside it. No other server is asked. Inner addresses of a network are not
fetched from, whoever sets them: use a folder there.

## Corlith's own catalogue and releases

The public keys that come with Corlith are in one place, `crates/corlith-core/src/official.rs`: the working
key of the list, its reserve, and the publisher's. A release is built with `CORLITH_RELEASE=1` in the
environment (`docker build --build-arg CORLITH_RELEASE=1`). It does not compile while one is missing, is no
key, or stands there twice; `cargo xtask release-keys` checks the same without building everything. A build made
without that switch works, but says at every start and on Browse that it has no keys for the official plugins.

After a change of the working key, the next release takes the new key **and the number of the reserve's
statement** (`CATALOGUE_CHARTER`; `catalogue appoint` prints it, and it is `charter.number` in `index.json`).
