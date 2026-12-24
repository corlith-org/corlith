# Download, check, install and upgrade

This guide is for someone who wants to run Corlith without building it. You type a few commands;
you do not need to be a developer. Settings, databases, reverse proxies, mail and backups are in
the [self-hosting guide](self-hosting.md).

> **There has been no release yet**, and Corlith is pre-release: do not run a real site on it.
> The commands below are for the first release onwards. Where they say `X.Y.Z`, put the version
> you downloaded, such as `0.1.0`.

## Which file is mine

Releases are on <https://github.com/corlith-org/corlith/releases>.

| Your computer | File |
|---|---|
| Windows (64-bit Intel or AMD) | `corlith-X.Y.Z-windows-x86_64.zip` |
| Mac with Apple silicon (M1 or later) | `corlith-X.Y.Z-macos-arm64.tar.gz` |
| Mac with an Intel processor | `corlith-X.Y.Z-macos-x86_64.tar.gz` |
| Linux, Intel or AMD | `corlith-X.Y.Z-linux-x86_64.tar.gz` |
| Linux, ARM 64-bit | `corlith-X.Y.Z-linux-arm64.tar.gz` |
| Docker | the image `ghcr.io/corlith-org/corlith:X.Y.Z` (nothing to download) |

macOS 13 or later is needed. On Linux you need a distribution with glibc 2.34 or later, such as
Ubuntu 22.04, Debian 12, Fedora 35 or Red Hat Enterprise Linux 9 and anything newer. Alpine Linux
uses another C library: use the Docker image there. On Linux, `uname -m` says `x86_64` (Intel or
AMD) or `aarch64` (ARM).

Download your file and `SHA256SUMS` into the same folder. For the second check below, also
download `SHA256SUMS.sigstore.json`.

## Check the download

Do this before you unpack. It takes a minute.

### 1. The file arrived whole

Linux:

```sh
sha256sum -c SHA256SUMS --ignore-missing
```

macOS:

```sh
shasum -a 256 -c SHA256SUMS --ignore-missing
```

Both must print your file name followed by `OK`.

Windows (PowerShell, in the download folder):

```powershell
$file = "corlith-X.Y.Z-windows-x86_64.zip"
$sum = (Get-FileHash $file -Algorithm SHA256).Hash.ToLower()
if (Select-String -Path SHA256SUMS -SimpleMatch "$sum  $file" -Quiet) { "OK" } else { "DO NOT USE THIS FILE" }
```

It must print `OK`.

This shows that the file is the one the list names. It does not show who made the list: someone
who could swap the file could swap the list too. The next check does.

### 2. It was built by Corlith's release process

Use one of these two tools. Both prove that the file was made by the release workflow of the
Corlith repository, from the version you name. Nobody holds a signing key that could be stolen:
the proof is a short-lived certificate that GitHub gives to that workflow, recorded in a public log.

**With cosign** (version 3 or later; no account needed). Install it as
[its documentation says](https://docs.sigstore.dev/cosign/system_config/installation/), then:

```sh
cosign verify-blob SHA256SUMS --bundle SHA256SUMS.sigstore.json --certificate-identity https://github.com/corlith-org/corlith/.github/workflows/release.yml@refs/tags/vX.Y.Z --certificate-oidc-issuer https://token.actions.githubusercontent.com
```

It must print `Verified OK`. Then check 1 again, since it is now a list you can trust.

**With the GitHub command line tool** (needs a free GitHub account). Install it from
<https://cli.github.com>, sign in once with `gh auth login`, then:

```sh
gh attestation verify YOUR-FILE --repo corlith-org/corlith --signer-workflow corlith-org/corlith/.github/workflows/release.yml --source-ref refs/tags/vX.Y.Z
```

It must say that verification succeeded.

If a check fails, do not run the file. Delete it, download again, and if it fails again report it
as [SECURITY.md](../../SECURITY.md) says.

### What the file contains

Each archive holds the list of the licences of the software inside it
(`THIRD-PARTY-LICENSES.txt`). Beside each archive, a `.cdx.json` file lists the same packages with
their versions, for security scanners (a CycloneDX software bill of materials). It is signed too:

```sh
gh attestation verify YOUR-FILE --repo corlith-org/corlith --signer-workflow corlith-org/corlith/.github/workflows/release.yml --source-ref refs/tags/vX.Y.Z --predicate-type https://cyclonedx.org/bom
```

## Install

Keep the program and your site apart, so that an upgrade replaces the first and leaves the second
alone. Make this layout:

```
corlith/
  program/   the unpacked download
  site/      your settings, and your data in site/storage
```

### Unpack

Linux and macOS, in a terminal, from the folder with the download (put your file's name):

```sh
mkdir -p ~/corlith/program ~/corlith/site/storage
chmod 700 ~/corlith/site/storage
tar -xzf corlith-X.Y.Z-linux-x86_64.tar.gz -C ~/corlith/program --strip-components=1
```

On a Mac, the system refuses to run a downloaded program that Apple has not registered, and
Corlith is not registered with Apple yet. After the checks above, lift the mark from these files:

```sh
xattr -dr com.apple.quarantine ~/corlith/program
```

Windows (PowerShell). The first line lifts the mark Windows puts on downloads; do it only after
the checks above.

```powershell
Unblock-File corlith-X.Y.Z-windows-x86_64.zip
New-Item -ItemType Directory -Force "$HOME\corlith\site\storage" | Out-Null
Expand-Archive corlith-X.Y.Z-windows-x86_64.zip -DestinationPath "$HOME\corlith"
Rename-Item "$HOME\corlith\corlith-X.Y.Z-windows-x86_64" program
```

Windows may still warn about an unknown publisher: the program carries no Windows code
signature yet.

### First start

Always run `corlith` from the `site` folder. `corlith setup` makes the site in your browser.

Linux and macOS:

```sh
cd ~/corlith/site
../program/corlith setup
```

Windows:

```powershell
cd $HOME\corlith\site
..\program\corlith.exe setup
```

1. Open <http://localhost:8080/setup> and give the **setup code** that the command prints.
2. Answer the steps: language, database, name and address, mail, a starting point, and your own
   account. The suggestions are right for a try on your own computer: the data is kept in an SQLite
   file in `site/storage`, so there is no database to set up.
3. At the end you are signed in, and the same command goes on as the site's server. Ctrl-C stops it.

From then on start the site with `../program/corlith serve` (Windows: `..\program\corlith.exe serve`).
In a second window, `../program/corlith doctor` says whether anything is wrong.

On a server you reach over the network, open an SSH tunnel first and give the site's real address in
the step "Site". That, setup from a script, and what to do when it stops half way are in
[Set up a new site](self-hosting.md#set-up-a-new-site).

### Settings

Setup writes them to `corlith.toml` in the `site` folder. It holds secrets: keep it to yourself, and
restart the server after you change it. For a site that others visit read
[Start-up checks in production](self-hosting.md#start-up-checks-in-production).

### Keep it running (Linux)

On a server, let the system start Corlith and restart it if it stops. As the administrator of the
machine, make `/etc/systemd/system/corlith.service`, with the name of the account that owns the
`corlith` folder:

```ini
[Unit]
Description=Corlith
After=network-online.target
Wants=network-online.target

[Service]
User=yourname
WorkingDirectory=/home/yourname/corlith/site
ExecStart=/home/yourname/corlith/program/corlith serve
Restart=on-failure

[Install]
WantedBy=multi-user.target
```

Then run `sudo systemctl enable --now corlith`. `sudo journalctl -u corlith` shows its messages.

On Windows and macOS there is no packaged service yet; the Docker image is the simpler way to run
a permanent site there.

### Docker

The image holds the program and everything it needs; your data lives in a volume.

```sh
docker run --rm -it -p 127.0.0.1:8080:8080 -v corlith-data:/app/storage ghcr.io/corlith-org/corlith:X.Y.Z setup
```

Open <http://localhost:8080/setup> and go through the steps as above. Then stop it with Ctrl-C and let
the site run:

```sh
docker run -d --name corlith --restart unless-stopped -p 8080:8080 -v corlith-data:/app/storage ghcr.io/corlith-org/corlith:X.Y.Z
```

The settings are in the volume too, in `corlith.toml`. See
[In a container](self-hosting.md#in-a-container).

Name a version, not `latest`, so that you choose when to upgrade. To check the image before you
run it:

```sh
cosign verify ghcr.io/corlith-org/corlith:X.Y.Z --certificate-identity https://github.com/corlith-org/corlith/.github/workflows/release.yml@refs/tags/vX.Y.Z --certificate-oidc-issuer https://token.actions.githubusercontent.com
```

It prints the digest of what it checked (`docker-manifest-digest`, `sha256:…`). Run exactly that:
put `ghcr.io/corlith-org/corlith@sha256:…` in the place of `ghcr.io/corlith-org/corlith:X.Y.Z` above. A
version's name is looked up again at each pull, a digest names one image for good.

## Upgrade

Read the entry of every version between yours and the new one in the
[changelog](../../CHANGELOG.md). **There is no downgrade**: the backup you make first is the way
back. The reasons behind the steps are in [Upgrade](self-hosting.md#upgrade).

1. Download and check the new version as above.
2. Back up, in the `site` folder, and check the backup. Keep the file somewhere else too. Set a
   [backup key](self-hosting.md#the-key) first, or anyone who has the file has your site.

   ```sh
   ../program/corlith backup create ../before-upgrade.corlith
   ../program/corlith backup verify ../before-upgrade.corlith
   ```

3. Stop the server (Ctrl-C, or `sudo systemctl stop corlith`). Stop every other server and worker
   of the same database too.
4. Rename `program` to `program-old`, and unpack the new version into a new `program` folder as
   under [Unpack](#unpack). Do not touch `site`.
5. Carry the database over, then start the server again. `deploy` says what it will do and asks
   you to type `yes`.

   ```sh
   ../program/corlith deploy
   ../program/corlith serve
   ```

6. Run `../program/corlith doctor`. When all is well, delete `program-old`.

With Docker, back up first, then replace the container. The volume stays.

```sh
docker exec corlith corlith backup create /app/storage/before-upgrade.corlith
docker cp corlith:/app/storage/before-upgrade.corlith .
docker pull ghcr.io/corlith-org/corlith:X.Y.Z
docker stop corlith && docker rm corlith
docker run --rm -it -v corlith-data:/app/storage -e CORLITH_APP__BASE_URL=https://cms.example.com -e CORLITH_HTTP__BEHIND_PROXY=false ghcr.io/corlith-org/corlith:X.Y.Z deploy
```

`deploy` asks you to type `yes`. Then run the `docker run -d ...` line of the install again with
the new version.

### If the upgrade goes wrong

Stop the server. Go back to the old program together with the data as it was: restore the backup
into an empty database with the old version, as [Restore](self-hosting.md#restore) says. Do not
just start the old program on the database the new one has changed.
