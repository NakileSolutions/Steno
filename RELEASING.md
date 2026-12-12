# Releasing a version

A version is a **signed tag** `vX.Y.Z` on `main`. Pushing it runs the **Release** workflow
(`.github/workflows/release.yml`), which builds the prebuilt packages, attests them and
attaches them to a draft release. The maintainer then signs and publishes it from their own
computer (`scripts/sign-release.sh`): **the release key never goes to GitHub**, and the
workflow cannot publish anything by itself. Installed apps detect the new release (GitHub
public API, every 6 hours) and offer to install it:

- **prebuilt install** (`scripts/install.sh` or the `.deb`): the app downloads the new
  package, checks it against the signed `SHA256SUMS`, then installs it (signed again on the
  Mac, `apt` on Linux);
- **build from source** (`make install`): the app moves the clone to the tag, checks its
  signature, then runs `make install`. If the build is blocked (missing tools), it offers the
  prebuilt package instead, after the user confirms (`steno update --install --prebuilt`).

## Steps

1. **Version pull request.** On a branch, change the version number everywhere (app, CLI,
   core, UI, sidecar; the script works on macOS and Linux):
   ```sh
   scripts/bump-version.sh 0.5.0
   git commit -am "Version 0.5.0"
   ```
   The script stops, naming the file, if one of them did not take the new number (edited by
   hand, reformatted), and a core test (`every_copy_of_the_version_agrees`) fails in CI when
   the copies disagree. Open a pull request; once CI is green, merge it into `main`.
2. **Tag** (signed with the SSH release key; administrators only):
   ```sh
   git checkout main && git pull
   git tag -s v0.5.0 -m "Sténo 0.5.0"
   git push origin v0.5.0
   ```
3. **The workflow** then, without anything else to do:
   - checks that the tag is annotated, carries its own name, points to a commit on `main`, is
     signed by a key from `crates/steno-core/release-signers` (read from `main`), and matches
     the version in `Cargo.toml`;
   - creates a **draft** release with notes generated from the pull requests;
   - builds both packages, in jobs that can only read the repository;
   - once both are built, a separate job (no checkout, no build) checks that each package is the
     one its build job produced, attests it (GitHub artifact attestation,
     `<file>.sigstore.json`) and attaches both to the draft:
     - `Steno-X.Y.Z-macos-arm64.tar.gz`: `Steno.app` (with the Swift sidecar), the `steno`
       CLI and `local-signing.sh`. It is signed ad hoc only: the installer signs it again on
       the user's Mac with the local "Steno Local Signing 2" identity, so macOS keeps its
       permissions across versions;
     - `steno_X.Y.Z_amd64.deb`: the Debian / Ubuntu package, built on Ubuntu 22.04 (the
       oldest supported system: binaries run on their build system's glibc or a newer one).
       The job fails if a binary needs a newer glibc than the package's `libc6` dependency
       (`tauri.conf.json`, kept equal to `MIN_GLIBC` in `scripts/install.sh` by a test), then
       installs and smoke-tests the package on the runner and in bare Ubuntu 22.04 / 24.04
       and Debian 12 / 13 containers;
   - checks that all four files are on the draft. It never publishes.
4. **Sign and publish**, on your computer, from an up-to-date clone (needs `gh` signed in,
   `git` and `ssh-keygen`):
   ```sh
   scripts/sign-release.sh 0.5.0
   ```
   The key is git's `user.signingkey` (the one that signed the tag), or `--key <file>`: a
   private key, or a public key whose private half is in the SSH agent (hardware key,
   Secretive, 1Password…). The script checks, before uploading anything:
   - the tag is signed by a key from `crates/steno-core/release-signers` (read from `main`)
     and is on `main`;
   - the release is still a draft and holds both packages and their attestations;
   - each package was built by `release.yml` from this tag (`gh attestation verify`);
   - the signature of `SHA256SUMS` (namespace `steno-release`) verifies against
     `release-signers`.

   `SHA256SUMS` lists both packages and `install.sh`, the installer as it is in the signed tag.
   Before asking, the script shows the keys that installer trusts: only yours should be there.
   It then attaches `install.sh`, `SHA256SUMS` and `SHA256SUMS.sig`, asks for confirmation
   (`--yes` to skip) and publishes. Installers refuse a release without a valid
   `SHA256SUMS.sig`.
5. **Check** the published release: both packages, both `.sigstore.json` files, `install.sh` and
   `SHA256SUMS` / `SHA256SUMS.sig` are there, and the notes read well. The notes are shown in Settings → Updates; edit them on GitHub if
   needed (the text can change, the files and the tag cannot).
6. **Keep this version's data folder**, in a small pull request once the release is published:
   ```sh
   fixtures/data-folders/generate.sh v0.5.0
   ```
   The script builds the tagged `steno` CLI and plays a made-up scenario with it (sample
   meeting, confidential meeting, project, settings, `.steno` export); the result goes to
   `fixtures/data-folders/v0.5.0/`. `crates/steno-cli/tests/data_folders.rs` opens every such
   folder with the current core, so a later change that loses data written by this version
   fails CI. A folder is never regenerated: it stands for what that version's users have on
   disk.

## Windows package (off for now)

The workflow can also build `Steno-X.Y.Z-windows-x64-setup.exe`, a per-user NSIS installer
(`app/src-tauri/tauri.windows.conf.json`; issue #971) that installs into
`%LOCALAPPDATA%\Programs\Steno`, outside Sténo's data folder (`app/src-tauri/windows/installer-hooks.nsh`). Its `windows` job is **off**: it runs only
when the repository variable `WINDOWS_RELEASE` is `true`. Releases go on without it meanwhile,
exactly as described above. The installer carries **no Authenticode signature**
(`docs/decisions.md`, D-005): like the other packages, it is attested and listed in the signed
`SHA256SUMS`, and `scripts/install.ps1` and the in-app update refuse it unless the signature and
the hash check out.

To turn it on, in this order:

1. Capture has been checked on a real Windows 11 machine (#958). The job builds the audio
   sidecar (`crates/steno-audio-windows`) and the local AI helper with the Makefile's `make
   sidecar llm` (Git Bash). Try the job first from a pull request: with the variable on, the dry run
   builds, installs silently, starts and uninstalls the installer on a Windows runner.
2. The pull request that publishes the first Windows package adds what D-005 asks: a Windows
   paragraph in `SECURITY.md` → *Signing*, a Windows section in the installation part of
   `README.md` and `README.fr.md` (what SmartScreen shows and how to go on, Smart App Control may
   refuse it, `install.ps1`), and the preview label in the release notes.
3. Turn the variable on (repository administrators): Settings → Secrets and variables → Actions →
   Variables, or `gh variable set WINDOWS_RELEASE --body true -R NakileSolutions/Steno`.

From then on, `attach` and `draft-complete` require the Windows installer and its attestation
like the other two packages, and `scripts/sign-release.sh` signs it with the rest: when the draft
holds it, `SHA256SUMS` also lists it and the tag's `install.ps1` (attached to the release), and the
script checks that `install.ps1` trusts the signing key. To stop publishing it, set the variable
to anything else; installed Windows apps then see no update for that version (no installer to
download). Once Windows is published for good, make the installer mandatory in
`sign-release.sh` (move it into `PACKAGES`).

## If something fails

- **A package job fails**: the release stays an unpublished draft that users never see, with no
  package on it (both are attached together). Fix the cause if it is in the workflow environment
  and re-run the failed jobs; the draft is reused. The packages already built are kept 7 days:
  after that, re-run all jobs. Both jobs build with the exact Rust version pinned in `release.yml`, so a re-run
  uses the same compiler as the first attempt (CONTRIBUTING.md, "Rust version").
- **The code itself is wrong**: never move or delete the tag. Delete the draft, fix it on
  `main`, and release the next patch version.
- **Signed, not published** (answered no, or `gh` failed): run the script again, or publish
  the draft on GitHub; it already carries the signature.
- **Already published**: releases are immutable (repository setting): files can no longer
  be added or replaced and the tag cannot move. Release the next version.

## Verifying a package

Anyone can check a package, or the release's `install.sh`, against the signed checksums (the installers run the same check
before installing anything; `release-signers` comes from `main`):

```sh
ssh-keygen -Y verify -f crates/steno-core/release-signers -I contact@getsteno.app \
  -n steno-release -s SHA256SUMS.sig < SHA256SUMS
shasum -a 256 -c --ignore-missing SHA256SUMS
```

and that it was built by this workflow from this tag (the signing script runs this check):

```sh
gh attestation verify Steno-0.5.0-macos-arm64.tar.gz \
  --bundle Steno-0.5.0-macos-arm64.tar.gz.sigstore.json \
  --repo NakileSolutions/Steno \
  --signer-workflow NakileSolutions/Steno/.github/workflows/release.yml \
  --source-ref refs/tags/v0.5.0
```

Without `--bundle`, `gh` fetches the attestation from GitHub instead.

## Rules

- Versions are published on `GetSteno/Steno` only. `NakileSolutions/Steno`, where Sténo lived up
  to 1.0.1, stays archived at 1.0.1, the version that moves installs to `GetSteno/Steno`
  (`docs/decisions.md`, D-010): never push a tag or publish a release there, and never delete
  that repository or its 1.0.1 release.

- `main` only accepts pull requests, with green CI and signed commits. The ruleset requires the
  `CI` check (`.github/rulesets/main.json`), which passes only when every CI job passed or was
  skipped by its path filter. The files in `.github/rulesets/` are the source of truth for the
  branch and tag rulesets: `scripts/check-rulesets.sh` (read-only) shows how the rulesets
  GitHub enforces differ from them; apply a file with
  `gh api -X PUT repos/NakileSolutions/Steno/rulesets/<id> --input .github/rulesets/<file>.json`.
- Only the version pull request changes the version number.
- From 1.0, the version number follows the stable interfaces listed in `docs/contracts.md`
  (Compatibility): a 1.x version only adds to them; a change that breaks one waits for 2.0.
  The release notes name what a version deprecates.
- Tags are signed with the SSH release key. The real checks are the **Release** workflow
  (keys read from `main`, tagged commit on `main`) and the app (keys compiled in, tag on
  `main`): `git verify-tag` against `crates/steno-core/release-signers` in the workflow, and
  the app's own SSH signature verifier (Rust, `crates/steno-core/src/updates/sshsig.rs`, no
  `ssh-keygen`). The tag ruleset
  (`.github/rulesets/tags.json`) only stops tags from being created, moved or deleted by
  anyone but administrators; it does not require signatures, which those checks verify. To change keys: first release, signed with the old
  key, a version that adds the new key to that file on `main` (and to `RELEASE_SIGNERS` in
  `scripts/install.sh`: a test keeps them identical), then sign the following versions with
  the new one. Each key line allows the `git` (tags) and `steno-release` (checksums)
  namespaces. The app's verifier is stricter than `ssh-keygen`: **Ed25519 keys only**
  (`ssh-ed25519`, not ECDSA, RSA or hardware `sk-` keys), and a line counts only with an
  explicit `namespaces="…"` option and no other option. A key of another type needs a release
  that teaches the verifier that algorithm before any version is signed with it.
- Release `X.Y.Z` before this was signed: `FIRST_SIGNED` in `scripts/install.sh` is the first
  version that carries `SHA256SUMS.sig`; older versions are still checked with their
  attestation (GitHub CLI needed). A test checks it is not after the next release.
- A published tag is never moved or deleted: if something is wrong, release the next version.
- `X.Y.Z` versions only, and no pre-release channel: a tag with a suffix (`v0.5.0-rc1`) starts
  no release workflow, and `scripts/bump-version.sh`, `scripts/sign-release.sh` and
  `scripts/install.sh` refuse such a version (a core test keeps them in step). To let testers
  try a risky change first, point them to the packages its pull request's CI builds (the
  unsigned `.deb` artifact, kept a week; `scripts/install.sh` does not install it), then
  release `X.Y.Z` once they are happy.
- Prebuilt packages exist for Apple Silicon Macs and Debian / Ubuntu amd64 only (Windows x64:
  not published yet, see "Windows package" above). Other
  machines (Intel Macs, arm64 Linux, other distributions) build from source.
