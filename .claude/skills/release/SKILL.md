---
name: release
description: Prepare a new Sténo version (X.Y.Z everywhere, release PR, signed tag). Use for "ship 0.3.0", "prepare a release", "bump the version".
---

# Release a version

Reference procedure: `RELEASING.md`. Tagging is restricted to administrators: an agent
prepares the PR and stops there, unless the maintainer explicitly asks for more.

1. Start from an up-to-date `main`, on a `version-X.Y.Z` branch.
2. `scripts/bump-version.sh X.Y.Z` (Cargo workspace including the Linux sidecar, Tauri, UI, Swift
   sidecar, lockfiles; the script works on macOS and Linux). It stops, naming the file, if one copy
   did not take the new number. Check the diff: only version numbers and lockfiles.
3. Signed commit "Version X.Y.Z", then a PR listing the user-visible changes since the
   previous version (`git log --oneline vPREVIOUS..`). The maintainer merges.
4. After the merge, by an administrator:
   `git checkout main && git pull && git tag -s vX.Y.Z -m "Sténo X.Y.Z" && git push origin vX.Y.Z`.
   The release workflow (`.github/workflows/release.yml`) checks the tag and drafts the GitHub
   release with both packages and their attestations. It holds no key and never publishes.
5. Then, on the maintainer's computer only (the release key never goes to GitHub or to an
   agent): `scripts/sign-release.sh X.Y.Z` checks the tag and attestations, signs
   `SHA256SUMS`, attaches it with `SHA256SUMS.sig` and publishes. Never run it for them.
6. A published tag is never moved or deleted: if something is wrong, release the next version.
7. Once the release is published, a small PR with its data folder:
   `fixtures/data-folders/generate.sh vX.Y.Z` (builds the tagged CLI, plays the made-up scenario,
   writes `fixtures/data-folders/vX.Y.Z/`). `cargo test -p steno-cli --test data_folders` must pass.

Reminder: installed apps update themselves, whether they came from the prebuilt package
(`scripts/install.sh`, the `.deb`) or from source (`make install`): a broken release reaches
both, and blocks their next automatic update (`RELEASING.md`).
Run `make test` (and `make install` on macOS, `make deb` on Linux) before opening the PR.
