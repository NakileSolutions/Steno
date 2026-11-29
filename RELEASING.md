# Releasing a version

A version is a **signed tag** `vX.Y.Z` on `main`. Pushing it runs the **Release** workflow
(`.github/workflows/release.yml`), which builds the prebuilt packages, attests them and
publishes the GitHub release. Installed apps detect the new release (GitHub public API, every
6 hours) and offer to install it:

- **prebuilt install** (`scripts/install.sh` or the `.deb`): the app downloads the new
  package, verifies its attestation, then installs it (signed again on the Mac, `apt` on
  Linux);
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
   Open a pull request; once CI is green, merge it into `main`.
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
   - builds both packages, each with a GitHub artifact attestation
     (`<file>.sigstore.json`), and attaches them to the draft:
     - `Steno-X.Y.Z-macos-arm64.tar.gz`: `Steno.app` (with the Swift sidecar), the `steno`
       CLI and `local-signing.sh`. It is signed ad hoc only: the installer signs it again on
       the user's Mac with the local "Steno Local Signing" identity, so macOS keeps its
       permissions across versions;
     - `steno_X.Y.Z_amd64.deb`: the Debian / Ubuntu package, installed and smoke-tested in
       the job;
   - publishes the release once all four files are on the draft.
4. **Check** the published release: both packages and both `.sigstore.json` files are there,
   and the notes read well. The notes are shown in Settings → Updates; edit them on GitHub if
   needed (the text can change, the files and the tag cannot).

## If something fails

- **A package job fails**: the release stays an unpublished draft that users never see. Fix
  the cause if it is in the workflow environment and re-run the failed jobs; the draft is
  reused.
- **The code itself is wrong**: never move or delete the tag. Delete the draft, fix it on
  `main`, and release the next patch version.
- **Already published**: releases are immutable (repository setting): files can no longer
  be added or replaced and the tag cannot move. Release the next version.

## Verifying a package

Anyone can check that a file was built by this workflow from this tag (the installers run the
same check before installing anything):

```sh
gh attestation verify Steno-0.5.0-macos-arm64.tar.gz \
  --bundle Steno-0.5.0-macos-arm64.tar.gz.sigstore.json \
  --repo NakileSolutions/Steno \
  --signer-workflow NakileSolutions/Steno/.github/workflows/release.yml \
  --source-ref refs/tags/v0.5.0
```

Without `--bundle`, `gh` fetches the attestation from GitHub instead.

## Rules

- `main` only accepts pull requests, with green CI and signed commits.
- Only the version pull request changes the version number.
- Tags are signed with the SSH release key. The real checks are the **Release** workflow
  (keys read from `main`, tagged commit on `main`) and the app (keys compiled in, tag on
  `main`): `git verify-tag` against `crates/steno-core/release-signers`. The tag ruleset's
  `required_signatures` rule does not protect much: administrators bypass the ruleset and are
  the only ones allowed to create tags. To change keys: first release, signed with the old
  key, a version that adds the new key to that file on `main`, then sign the following
  versions with the new one.
- A published tag is never moved or deleted: if something is wrong, release the next version.
- `X.Y.Z` versions only. A tag with a suffix (`v0.5.0-rc1`) is published as a
  **pre-release** and is never offered to installed apps.
- Prebuilt packages exist for Apple Silicon Macs and Debian / Ubuntu amd64 only. Other
  machines (Intel Macs, arm64 Linux, other distributions) build from source.
