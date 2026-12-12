use super::explain::{FAILURE_CAUSES, INSTALL_SCRIPT, explain_failure, sources_blocker};
use super::install::{app_dir_of, build_release, fetch_origin};
use super::sshsig::testing::TestKey;
use super::verify::{check_release_commit, git};
use super::*;
use std::process::Command;

/// `git -C <dir>` for the repositories the tests create, without the user's global or system
/// configuration (signing program, hooks through `core.hooksPath`…): the tests get the same
/// result on every machine, and nothing of the user's runs on their commits.
fn test_git(dir: &Path) -> Command {
    let mut c = Command::new("git");
    c.env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1").args(["-c", "core.hooksPath=/dev/null", "-C"]).arg(dir);
    c
}

/// Folder of empty executables named `names`, to stand for installed tools in a `PATH`.
#[cfg(unix)]
fn fake_tools(dir: &Path, names: &[&str]) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    for name in names {
        std::fs::write(bin.join(name), "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(bin.join(name), std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    bin
}

#[test]
fn known_install_failures_are_explained() {
    let p = Path::new("/tmp/update.log");
    let ex = |log: &str| explain_failure(log, p);
    // Only the last run counts.
    let old_then_new = "=== a ===\nxcrun: error: invalid active developer path\n\n=== b ===\nerror: No space left on device\n";
    assert!(ex(old_then_new).unwrap().contains("disque est plein"));
    assert!(
        ex("\n=== x ===\nxcrun: error: invalid active developer path (/Library/Developer/CommandLineTools)")
            .unwrap()
            .contains("xcode-select --install")
    );
    assert!(ex("\n=== x ===\nerror: linker `cc` not found").unwrap().contains("build-essential"));
    assert!(ex("\n=== x ===\nPackage webkit2gtk-4.1 was not found in the pkg-config search path.").unwrap().contains("make deps"));
    assert!(ex("\n=== x ===\nerror: package `foo` cannot be built because it requires rustc 1.99").unwrap().contains("rustup update"));
    assert!(
        ex("\n=== x ===\n❌ Node.js v18.2.0 is too old: version 26.13.1 or later is needed (older releases have known vulnerabilities).")
            .unwrap()
            .contains("node@26")
    );
    assert!(ex("\n=== x ===\ncurl: (6) Could not resolve host: github.com").unwrap().contains("connexion"));
    assert!(
        ex("\n=== x ===\nError: verification failed: this file does not come from the expected release.")
            .unwrap()
            .contains("rien n'a été installé")
    );
    assert!(ex("\n=== x ===\nError: ssh-keygen is needed to verify the download.").unwrap().contains("openssh-client"));
    assert!(
        ex("\n=== x ===\nError: the signature of v0.8.0 is missing from the release: not installing.")
            .unwrap()
            .contains("rien n'a été installé")
    );
    assert!(ex("\n=== x ===\nError executing command as another user: Not authorized").unwrap().contains("autorisation"));
    let too_old = "système plus récent";
    assert!(
        ex("\n=== x ===\nError: the prebuilt package needs a newer system: glibc 2.35 or later, this one has glibc 2.31.")
            .unwrap()
            .contains(too_old)
    );
    assert!(
        ex("\n=== x ===\nThe following packages have unmet dependencies:\n steno : Depends: libc6 (>= 2.35) but 2.31-0ubuntu9 is to be installed\nE: Unable to correct problems, you have held broken packages.")
            .unwrap()
            .contains(too_old)
    );
    assert!(ex("\n=== x ===\nsomething else broke").is_none());
    // The log path is shown, and every message has an English translation.
    let m = ex("\n=== x ===\nENOSPC").unwrap();
    assert!(m.ends_with("(journal : /tmp/update.log)"), "{m}");
    for (_, fr) in FAILURE_CAUSES {
        let en = crate::i18n_messages::localize("en", &fr.replace("{}", "/tmp/update.log"));
        assert!(en.starts_with("Installation failed: ") && en.ends_with("(log: /tmp/update.log)"), "untranslated: {en}");
    }
}

#[cfg(unix)]
#[test]
fn outils_manquants() {
    use super::explain::tools_blocker;
    let nowhere = std::ffi::OsStr::new("/dossier/inexistant");
    let all = if cfg!(target_os = "macos") { vec!["cargo", "npm", "make"] } else { vec!["cargo", "npm", "make", "pkg-config", "cc"] };
    assert_eq!(missing_tools(nowhere).len(), all.len());
    assert!(missing_tools(nowhere).iter().all(|t| t.contains(": ")), "each tool says how to install it");
    // Tools found in the given PATH only, whatever this machine has installed.
    let d = tempfile::tempdir().unwrap();
    let only_make = fake_tools(&d.path().join("make"), &["make"]);
    let missing = missing_tools(only_make.as_os_str());
    assert_eq!(missing.len(), all.len() - 1, "{missing:?}");
    assert!(missing.iter().all(|t| !t.starts_with("make")), "{missing:?}");
    let everything = fake_tools(&d.path().join("all"), &all);
    assert_eq!(missing_tools(everything.as_os_str()), Vec::<&str>::new());
    let e = tools_blocker(nowhere).unwrap();
    assert!(e.contains("outils manquants") && e.contains("Rust: https://rustup.rs"), "{e}");
}

/// The `PATH` an update built from source runs with (macOS and Linux only).
#[cfg(unix)]
#[test]
fn path_de_compilation() {
    let p = crate::paths::effective_path().to_string_lossy().into_owned();
    assert!(p.split(':').any(|d| d == "/usr/bin"));
    let n = p.split(':').count();
    let uniq: std::collections::HashSet<_> = p.split(':').collect();
    assert_eq!(uniq.len(), n, "pas de doublon ajouté");
}

#[test]
fn embedded_install_script_verifies_the_release() {
    // The in-app update must never install a package without checking the release signature
    // (or, for versions released before signed checksums, its attestation).
    for needle in [
        "ssh-keygen -Y verify",
        "-n steno-release",
        "SHA256SUMS.sig",
        "does not match the signed SHA256SUMS",
        "gh attestation verify",
        "--signer-workflow",
        "--source-ref \"refs/tags/v$VERSION\"",
        "--bundle",
        "local-signing.sh",
    ] {
        assert!(INSTALL_SCRIPT.contains(needle), "install.sh no longer contains {needle}");
    }
}

/// Issue #327: on Linux too, the speech models are downloaded right after the package, so that
/// the first meeting transcribes at once. A failed download does not fail the install.
#[test]
fn install_script_prefetches_the_speech_models_on_linux() {
    let start = INSTALL_SCRIPT.find("if [ \"$OS\" = Linux ]; then").expect("no Linux install branch");
    let linux = &INSTALL_SCRIPT[start..];
    let linux = &linux[..linux.find("exit 0").expect("the Linux branch no longer ends with exit 0")];
    assert!(linux.contains("/usr/bin/steno-audio"), "the packaged sidecar is not used");
    assert!(linux.contains("--prefetch-models \\\n"), "the models are not downloaded after the package");
    assert!(linux.contains("|| say \"Model download failed"), "a failed download must not fail the install");
}

/// Value of `NAME='…'` (or `NAME=…`) in the install script.
fn install_script_value(name: &str) -> String {
    let start = INSTALL_SCRIPT.find(&format!("\n{name}=")).map(|i| i + name.len() + 2).unwrap_or_else(|| panic!("no {name} in install.sh"));
    let rest = &INSTALL_SCRIPT[start..];
    match rest.strip_prefix('\'') {
        Some(quoted) => quoted[..quoted.find('\'').unwrap_or(0)].to_string(),
        None => rest.lines().next().unwrap_or("").to_string(),
    }
}

#[test]
fn install_script_carries_the_release_keys() {
    // Same keys as the app and the release workflow, and allowed to sign release checksums.
    let keys: Vec<&str> = RELEASE_SIGNERS.lines().filter(|l| !l.trim().is_empty() && !l.starts_with('#')).collect();
    assert!(!keys.is_empty());
    assert!(keys.iter().all(|k| k.contains("namespaces=\"") && k.contains("steno-release")), "{keys:?}");
    assert_eq!(install_script_value("RELEASE_SIGNERS").lines().collect::<Vec<_>>(), keys, "update RELEASE_SIGNERS in scripts/install.sh");
}

#[test]
fn every_future_release_is_signed() {
    // Versions older than FIRST_SIGNED fall back to the GitHub attestation: the next release
    // must not be one of them.
    let first = install_script_value("FIRST_SIGNED");
    assert!(valid_version(&first), "{first}");
    let mut parts: Vec<u64> = CURRENT.split('.').map(|p| p.parse().unwrap_or(0)).collect();
    parts[2] += 1;
    let next_patch = format!("{}.{}.{}", parts[0], parts[1], parts[2]);
    assert!(!newer(&first, &next_patch), "FIRST_SIGNED {first} is after the next release ({next_patch})");
}

#[test]
fn every_copy_of_the_version_agrees() {
    // scripts/bump-version.sh rewrites the version in each of these files; each one has its own
    // consumer (.deb Version and Steno.app's version: tauri.conf.json; the macOS sidecar's
    // `ready` message: Protocol.swift). One left behind would ship a package whose version
    // disagrees with the app's (#244).
    let json = |text: &str| -> serde_json::Value { serde_json::from_str(text).unwrap() };
    let tauri = json(include_str!("../../../../app/src-tauri/tauri.conf.json"));
    let package = json(include_str!("../../../../app/ui/package.json"));
    let lock = json(include_str!("../../../../app/ui/package-lock.json"));
    let plist = include_str!("../../../../audio/StenoAudio/Info.plist");
    let plist_version = plist
        .split("<key>CFBundleShortVersionString</key>")
        .nth(1)
        .and_then(|rest| rest.trim_start().strip_prefix("<string>")?.split("</string>").next());
    let swift = include_str!("../../../../audio/StenoAudio/Sources/StenoAudioKit/Protocol.swift");
    let swift_version = swift.lines().find_map(|l| l.trim().strip_prefix("static let version = \"")?.strip_suffix('"'));
    let copies = [
        ("app/src-tauri/tauri.conf.json", tauri["version"].as_str()),
        ("app/ui/package.json", package["version"].as_str()),
        ("app/ui/package-lock.json", lock["version"].as_str()),
        ("app/ui/package-lock.json (packages[\"\"])", lock["packages"][""]["version"].as_str()),
        ("audio/StenoAudio/Info.plist", plist_version),
        ("audio/StenoAudio/Sources/StenoAudioKit/Protocol.swift", swift_version),
    ];
    for (file, version) in copies {
        assert_eq!(version, Some(CURRENT), "{file} disagrees with Cargo.toml ({CURRENT}): scripts/bump-version.sh");
    }
}

#[test]
fn install_script_checks_the_glibc_the_package_depends_on() {
    // install.sh refuses, before downloading, a system older than the package's libc6
    // dependency (which the Release workflow checks against the binaries it builds).
    let conf: serde_json::Value = serde_json::from_str(include_str!("../../../../app/src-tauri/tauri.conf.json")).unwrap();
    let depends = conf["bundle"]["linux"]["deb"]["depends"].as_array().unwrap();
    let libc6: Vec<&str> = depends.iter().filter_map(|d| d.as_str()?.strip_prefix("libc6 (>= ")?.strip_suffix(')')).collect();
    assert_eq!(libc6, [install_script_value("MIN_GLIBC").as_str()], "update MIN_GLIBC in scripts/install.sh");
    assert!(INSTALL_SCRIPT.contains("older \"$GLIBC.0\" \"$MIN_GLIBC.0\""), "install.sh no longer checks the glibc");
}

#[test]
fn install_script_checks_the_macos_the_app_needs() {
    // install.sh refuses, before downloading, a macOS older than the app's minimum: the app and
    // its audio sidecar cannot start there.
    let conf: serde_json::Value = serde_json::from_str(include_str!("../../../../app/src-tauri/tauri.conf.json")).unwrap();
    let min = conf["bundle"]["macOS"]["minimumSystemVersion"].as_str().unwrap();
    assert_eq!(install_script_value("MIN_MACOS"), min, "update MIN_MACOS in scripts/install.sh");
    assert!(INSTALL_SCRIPT.contains("older \"$MACOS.0\" \"$MIN_MACOS.0\""), "install.sh no longer checks the macOS version");
}

#[test]
fn committed_main_ruleset_requires_the_aggregate_ci_check() {
    // .github/rulesets/ is the source of truth for the live rulesets (#238, scripts/check-rulesets.sh):
    // the one required check is ci.yml's aggregate job, which waits for every other job (#239).
    let main: serde_json::Value = serde_json::from_str(include_str!("../../../../.github/rulesets/main.json")).unwrap();
    let rules = main["rules"].as_array().unwrap();
    let checks = rules.iter().find(|r| r["type"] == "required_status_checks").unwrap();
    let contexts: Vec<&str> =
        checks["parameters"]["required_status_checks"].as_array().unwrap().iter().map(|c| c["context"].as_str().unwrap()).collect();
    let ci = include_str!("../../../../.github/workflows/ci.yml");
    let aggregate = ci.split("\n  ci-ok:\n").nth(1).unwrap().lines().find_map(|l| l.trim().strip_prefix("name: ")).unwrap();
    assert_eq!(contexts, [aggregate], "main.json requires ci.yml's ci-ok job, by its name");
    let types: Vec<&str> = rules.iter().map(|r| r["type"].as_str().unwrap()).collect();
    for rule in ["pull_request", "required_signatures", "required_linear_history", "non_fast_forward", "deletion"] {
        assert!(types.contains(&rule), "main.json lost {rule}");
    }
    let tags: serde_json::Value = serde_json::from_str(include_str!("../../../../.github/rulesets/tags.json")).unwrap();
    assert_eq!(tags["target"], "tag");
}

#[test]
fn release_builds_cannot_write_to_the_release() {
    // Dependencies and their build scripts run in the build jobs: with a write or attestation
    // token there, one could replace a draft's files or create the provenance that
    // sign-release.sh trusts (#899). Only the job that checks out and builds nothing can.
    let release = include_str!("../../../../.github/workflows/release.yml");
    for job in ["macos", "linux", "windows", "handoff"] {
        let body = workflow_job(release, job);
        assert!(body.contains("    permissions:\n      contents: read\n"), "{job} is not read only:\n{body}");
        assert!(!body.contains(": write") && !body.contains("github.token"), "{job} gets a write token:\n{body}");
    }
    for job in ["macos", "linux", "windows"] {
        assert!(workflow_job(release, job).contains("persist-credentials: false"), "{job} keeps the checkout token");
    }
    let attach = workflow_job(release, "attach");
    for forbidden in ["actions/checkout@", "cargo ", "make ", "npm ", "pip "] {
        assert!(!attach.contains(forbidden), "the attach job builds or checks out ({forbidden}):\n{attach}");
    }
    // The dry run checks the hand-over exactly as the release does.
    let collect = |job: &str| {
        let body = workflow_job(release, job);
        let start = body.find("      - uses: actions/download-artifact@").unwrap();
        let end = body.find("| sha256sum --check --strict\n").unwrap();
        body[start..end].to_string()
    };
    assert_eq!(collect("handoff"), collect("attach"));
    assert!(release.contains("--require-hashes --only-binary=:all: -r .github/release-requirements.txt"), "unhashed pip install");
    // What the packages are made of: Cargo.lock, nothing newer.
    let makefile = include_str!("../../../../Makefile");
    let builds: Vec<&str> = makefile.lines().filter(|l| l.contains("tauri build ") || l.contains("cargo build $(CARGO_PROFILE)")).collect();
    assert_eq!(builds.len(), 4, "{builds:?}");
    assert!(builds.iter().all(|l| l.contains("--locked")), "{builds:?}");
    assert!(makefile.contains("cargo build --release -p steno-cli --locked"), "make cli");
    // The Windows job builds the sidecar and the local AI helper with make (checked above), and
    // the CLI and the app itself: each of those builds is locked too.
    let windows = workflow_job(release, "windows").replace("\\\n", " ");
    assert!(windows.contains("make sidecar llm PROFILE=release"), "{windows}");
    let builds: Vec<&str> = windows.lines().filter(|l| l.contains("cargo build") || l.contains("tauri build")).collect();
    assert_eq!(builds.len(), 2, "{builds:?}");
    assert!(builds.iter().all(|l| l.contains("--locked")), "{builds:?}");
}

#[test]
fn windows_release_is_off_until_turned_on_and_then_required() {
    // Off by default (#971): no Windows audio sidecar yet (#961), and D-005 asks the pull request
    // that publishes the first Windows package to document it. Once on, nothing is published
    // without it.
    let release = include_str!("../../../../.github/workflows/release.yml");
    let windows = workflow_job(release, "windows");
    assert!(windows.contains("    if: ${{ !cancelled() && vars.WINDOWS_RELEASE == 'true' &&"), "{windows}");
    assert!(!windows.contains("signCommand") && !windows.contains("signtool"), "D-005: unsigned preview");
    assert!(windows.contains("dist/Steno-$VERSION-windows-x64-setup.exe"), "the asset name install.ps1 and the core download");
    let required = "(needs.windows.result == 'success' || (needs.windows.result == 'skipped' && vars.WINDOWS_RELEASE != 'true'))";
    for job in ["handoff", "attach"] {
        assert!(workflow_job(release, job).contains(required), "{job} must require the Windows package when it is on");
    }
    let complete = workflow_job(release, "draft-complete");
    assert!(
        complete.contains("WINDOWS: ${{ vars.WINDOWS_RELEASE == 'true' }}") && complete.contains("windows-x64-setup.exe"),
        "{complete}"
    );
    let sign = include_str!("../../../../scripts/sign-release.sh");
    assert!(sign.contains("Steno-$VERSION-windows-x64-setup.exe"), "sign-release.sh signs the Windows installer when the draft has it");
}

#[test]
fn releases_are_x_y_z_only() {
    // No pre-release channel (#245): a suffixed tag (v0.5.0-rc1) must not start a release that
    // the scripts and installers would then refuse, and every script accepts the same versions
    // as `valid_version`.
    let workflow = include_str!("../../../../.github/workflows/release.yml");
    assert!(workflow.contains("tags: [\"v[0-9]+.[0-9]+.[0-9]+\"]"), "release.yml starts for vX.Y.Z tags only");
    assert!(!workflow.contains("--prerelease"), "release.yml drafts no pre-release");
    let x_y_z = r"grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+$'";
    for (name, script) in [
        ("bump-version.sh", include_str!("../../../../scripts/bump-version.sh")),
        ("sign-release.sh", include_str!("../../../../scripts/sign-release.sh")),
        ("install.sh", INSTALL_SCRIPT),
    ] {
        assert!(script.contains(x_y_z), "{name} checks the version with {x_y_z}");
    }
    assert!(valid_version("0.5.0") && !valid_version("0.5.0-rc1"));
}

/// Runs scripts/sign-release.sh on a throwaway repository: its own key, `main` moved on after
/// the signed tag v9.9.9, and a fake `gh` that keeps what the script uploads. The installer of
/// the tag trusts the release key, or another one. `windows`: the draft also holds the Windows
/// installer, and the tag's install.ps1 trusts the release key (`Some(true)`) or another one.
/// Returns the script's success, its output, the folder of uploaded files and the installer of
/// the tag.
#[cfg(unix)]
fn run_sign_release(d: &Path, installer_trusts_the_release_key: bool, windows: Option<bool>) -> (bool, String, PathBuf, String) {
    use std::os::unix::fs::PermissionsExt;
    let (src, bin, uploaded) = (d.join("src"), d.join("bin"), d.join("uploaded"));
    for dir in [&src.join("scripts"), &src.join("crates/steno-core"), &bin, &uploaded] {
        std::fs::create_dir_all(dir).unwrap();
    }
    let signer = |name: &str| {
        let key = d.join(name);
        let made = Command::new("ssh-keygen").args(["-q", "-t", "ed25519", "-N", "", "-f"]).arg(&key).status().unwrap();
        assert!(made.success(), "this test needs ssh-keygen (OpenSSH)");
        let public = std::fs::read_to_string(key.with_extension("pub")).unwrap();
        format!("publication@test namespaces=\"git,steno-release\" {}", public.trim())
    };
    let (release, other) = (signer("key"), signer("other"));
    let trusted = if installer_trusts_the_release_key { &release } else { &other };
    let installer: String = INSTALL_SCRIPT
        .lines()
        .map(|l| if l.starts_with("RELEASE_SIGNERS=") { format!("RELEASE_SIGNERS='{trusted}'\n") } else { format!("{l}\n") })
        .collect();
    std::fs::write(src.join("scripts/install.sh"), &installer).unwrap();
    let ps1_trusts = if windows.unwrap_or(true) { &release } else { &other };
    let ps1: String = INSTALL_PS1
        .lines()
        .map(|l| if l.starts_with("$ReleaseSigners = ") { format!("$ReleaseSigners = '{ps1_trusts}'\n") } else { format!("{l}\n") })
        .collect();
    std::fs::write(src.join("scripts/install.ps1"), &ps1).unwrap();
    std::fs::write(src.join("scripts/sign-release.sh"), include_str!("../../../../scripts/sign-release.sh")).unwrap();
    std::fs::write(src.join("crates/steno-core/release-signers"), format!("{release}\n")).unwrap();
    let key = format!("user.signingkey={}", d.join("key").display());
    let g = |args: &[&str]| {
        let identity = ["-c", "user.email=t@t", "-c", "user.name=t", "-c", "commit.gpgsign=false"];
        let signing = ["-c", "gpg.format=ssh", "-c", "gpg.ssh.program=ssh-keygen", "-c", &key];
        let o = test_git(&src).args(identity).args(signing).args(args).output().unwrap();
        assert!(o.status.success(), "{args:?} : {}", String::from_utf8_lossy(&o.stderr));
    };
    g(&["init", "-q", "-b", "main"]);
    g(&["add", "-A"]);
    g(&["commit", "-q", "-m", "9.9.9"]);
    g(&["tag", "-s", "v9.9.9", "-m", "9.9.9"]);
    std::fs::write(src.join("scripts/install.sh"), format!("{installer}# merged after the tag\n")).unwrap();
    g(&["commit", "-q", "-a", "-m", "later"]);
    let clone = d.join("clone");
    assert!(test_git(d).args(["clone", "-q"]).arg(&src).arg(&clone).status().unwrap().success());
    let gh = r#"#!/bin/sh
case "$1 $2" in
  "auth status" | "attestation verify" | "release edit") ;;
  "release view")
    case "$*" in
      *isDraft*) echo true ;;
      *) files="Steno-9.9.9-macos-arm64.tar.gz steno_9.9.9_amd64.deb"
         if [ "$FAKE_WINDOWS" = 1 ]; then files="$files Steno-9.9.9-windows-x64-setup.exe"; fi
         for f in $files; do echo "$f"; echo "$f.sigstore.json"; done ;;
    esac ;;
  "release download")
    while [ $# -gt 0 ]; do case "$1" in -D) dir=$2; shift ;; -p) echo "$2" > "$dir/$2"; shift ;; esac; shift; done ;;
  "release upload") for a in "$@"; do if [ -f "$a" ]; then cp "$a" "$FAKE_UPLOADED/"; fi; done ;;
  *) echo "unexpected: gh $*" >&2; exit 1 ;;
esac
"#;
    std::fs::write(bin.join("gh"), gh).unwrap();
    std::fs::set_permissions(bin.join("gh"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let out = Command::new("sh")
        .arg(clone.join("scripts/sign-release.sh"))
        .args(["9.9.9", "--yes", "--key"])
        .arg(d.join("key"))
        .env("PATH", format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()))
        .env("FAKE_UPLOADED", &uploaded)
        .env("FAKE_WINDOWS", if windows.is_some() { "1" } else { "0" })
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("SSH_AUTH_SOCK")
        .env_remove("STENO_RELEASE_KEY")
        .output()
        .unwrap();
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    (out.status.success(), text, uploaded, installer)
}

#[cfg(unix)]
#[test]
fn releases_carry_their_signed_installer() {
    // The installer can come from the release, covered by the offline key, and not only from
    // `main` (#898).
    let d = tempfile::tempdir().unwrap();
    let (ok, text, uploaded, installer) = run_sign_release(d.path(), true, None);
    assert!(ok, "{text}");
    assert_eq!(std::fs::read_to_string(uploaded.join("install.sh")).unwrap(), installer, "the installer of the tag, not of main");
    let sums = std::fs::read_to_string(uploaded.join("SHA256SUMS")).unwrap();
    let listed: Vec<&str> = sums.lines().filter_map(|l| l.split_whitespace().nth(1)).collect();
    assert_eq!(listed, ["Steno-9.9.9-macos-arm64.tar.gz", "steno_9.9.9_amd64.deb", "install.sh"]);
    // The Rust verifier accepts what the release script signed, for checksums only.
    let sig = std::fs::read(uploaded.join("SHA256SUMS.sig")).unwrap();
    let signers = std::fs::read_to_string(d.path().join("src/crates/steno-core/release-signers")).unwrap();
    assert!(sshsig::verify(&signers, "steno-release", sums.as_bytes(), &sig).is_ok());
    assert!(sshsig::verify(&signers, "git", sums.as_bytes(), &sig).is_err());
    assert!(sshsig::verify(&signers, "steno-release", format!("{sums} ").as_bytes(), &sig).is_err());
    // The keys shown to the maintainer are the installer's, and nothing else of it.
    let shown = text.split("trusts:\n").nth(1).unwrap().split("install.sh, SHA256SUMS").next().unwrap();
    assert!(shown.lines().count() == 1 && shown.contains("ssh-ed25519"), "{shown}");
}

#[cfg(unix)]
#[test]
fn an_installer_that_could_not_verify_its_release_is_not_published() {
    let d = tempfile::tempdir().unwrap();
    let (ok, text, uploaded, _) = run_sign_release(d.path(), false, None);
    assert!(!ok && text.contains("does not trust this key"), "{text}");
    assert_eq!(std::fs::read_dir(uploaded).unwrap().count(), 0, "{text}");
}

#[cfg(unix)]
#[test]
fn a_windows_installer_on_the_draft_is_signed_with_its_install_script() {
    // While WINDOWS_RELEASE is off the draft has no Windows installer, and nothing changes
    // (tests above). Once it is on, the installer and install.ps1 are listed and signed.
    let d = tempfile::tempdir().unwrap();
    let (ok, text, uploaded, _) = run_sign_release(d.path(), true, Some(true));
    assert!(ok, "{text}");
    let sums = std::fs::read_to_string(uploaded.join("SHA256SUMS")).unwrap();
    let listed: Vec<&str> = sums.lines().filter_map(|l| l.split_whitespace().nth(1)).collect();
    let expected =
        ["Steno-9.9.9-macos-arm64.tar.gz", "steno_9.9.9_amd64.deb", "Steno-9.9.9-windows-x64-setup.exe", "install.sh", "install.ps1"];
    assert_eq!(listed, expected);
    let ps1 = std::fs::read_to_string(uploaded.join("install.ps1")).unwrap();
    assert!(ps1.contains("function Assert-Release"), "the install.ps1 of the tag");
    // An install.ps1 that could not verify the release stops everything.
    let d = tempfile::tempdir().unwrap();
    let (ok, text, uploaded, _) = run_sign_release(d.path(), true, Some(false));
    assert!(!ok && text.contains("the install.ps1 of v9.9.9 does not trust this key"), "{text}");
    assert_eq!(std::fs::read_dir(uploaded).unwrap().count(), 0, "{text}");
}

#[test]
fn workflow_artifacts_expire_within_a_week() {
    // Without `retention-days`, an upload stays 90 days: every pull request's unsigned 30 MB
    // .deb piled up in the repository's artifacts, where it could pass for a release (#251).
    for (name, workflow) in [
        ("ci.yml", include_str!("../../../../.github/workflows/ci.yml")),
        ("release.yml", include_str!("../../../../.github/workflows/release.yml")),
        ("contributors.yml", include_str!("../../../../.github/workflows/contributors.yml")),
    ] {
        // Each step starts with `- `: the upload step runs from its `uses:` line to the next step.
        let steps: Vec<&str> = workflow.split("\n      - ").collect();
        let uploads: Vec<&&str> = steps.iter().filter(|s| s.contains("uses: actions/upload-artifact@")).collect();
        assert!(!uploads.is_empty(), "{name}: no artifact upload found");
        for upload in uploads {
            let days = upload.lines().find_map(|l| l.trim().strip_prefix("retention-days:")).map(|d| d.trim().parse::<u32>());
            assert!(matches!(days, Some(Ok(1..=7))), "{name}: an upload keeps its artifact more than 7 days:\n{upload}");
        }
    }
}

#[test]
fn ci_runs_the_installer_and_requires_every_job() {
    let ci = include_str!("../../../../.github/workflows/ci.yml");
    // The one required check (ci-ok) waits for every other job: one missing from its `needs`
    // could fail without blocking the merge.
    let mut jobs: Vec<&str> = ci
        .lines()
        .skip_while(|l| *l != "jobs:")
        .filter_map(|l| l.strip_prefix("  ")?.strip_suffix(':'))
        .filter(|j| !j.starts_with([' ', '#']) && *j != "ci-ok")
        .collect();
    let needs = ci.lines().skip_while(|l| *l != "  ci-ok:").find_map(|l| l.trim().strip_prefix("needs: [")).unwrap();
    let mut needed: Vec<&str> = needs.trim_end_matches(']').split(',').map(str::trim).collect();
    jobs.sort();
    needed.sort();
    assert_eq!(needed, jobs, "ci-ok needs every job");
    // install.sh, served from main to every new user, is run for real when it changes, and a
    // tampered download must install nothing (#259).
    let install = ci.split("\n  install:\n").nth(1).unwrap().split("\n  ci-ok:\n").next().unwrap();
    assert!(install.contains(r#"sh scripts/install.sh "$STENO_TEST_VERSION" 2>&1 | tee"#), "{install}");
    assert!(
        install.contains("does not match the signed SHA256SUMS. Nothing was installed.") && install.contains("dpkg -s steno"),
        "{install}"
    );
    assert!(ci.contains(r"grep -qE '^(scripts/install\.sh|"), "the installer job no longer runs when install.sh changes");
}

#[test]
fn ci_keeps_a_result_for_every_commit_on_main() {
    // GitHub keeps one pending run per concurrency group and cancels the others: with a group
    // per branch, merges close together left commits on main untested (#884).
    let ci = include_str!("../../../../.github/workflows/ci.yml");
    let concurrency = ci.split("\nconcurrency:\n").nth(1).unwrap().split("\n\n").next().unwrap();
    assert!(concurrency.contains("group: ci-${{ github.event.pull_request.number || github.sha }}"), "{concurrency}");
    assert!(concurrency.contains("cancel-in-progress: ${{ github.event_name == 'pull_request' }}"), "{concurrency}");
}

/// The `toolchain:` inputs of a workflow, with the job each one is in.
fn workflow_toolchains(workflow: &str) -> Vec<(String, String)> {
    let mut job = String::new();
    let mut found = Vec::new();
    for line in workflow.lines() {
        // Jobs are the two-space-indented keys under `jobs:`.
        if let Some(name) = line.strip_prefix("  ").and_then(|l| l.strip_suffix(':'))
            && !name.starts_with([' ', '#'])
        {
            job = name.to_string();
        }
        if let Some(value) = line.trim_start().strip_prefix("toolchain:") {
            let value = value.split(" #").next().unwrap_or(value);
            found.push((job.clone(), value.trim().trim_matches('"').to_string()));
        }
    }
    found
}

#[test]
fn ci_and_releases_build_with_one_pinned_rust() {
    // Not "stable": a new Rust release would bring new warn-by-default lints, which turn every
    // pull request red, and a re-run release job would use another compiler (#257). Every job
    // installs the same exact version (CONTRIBUTING.md says how to bump it), except the MSRV
    // job, which checks the oldest Rust Cargo.toml accepts.
    let ci = workflow_toolchains(include_str!("../../../../.github/workflows/ci.yml"));
    let release = workflow_toolchains(include_str!("../../../../.github/workflows/release.yml"));
    let rust_version =
        include_str!("../../../../Cargo.toml").lines().find_map(|l| l.strip_prefix("rust-version = \"")?.strip_suffix('"')).unwrap();
    let (msrv, pinned): (Vec<_>, Vec<_>) = ci.iter().chain(&release).partition(|(job, _)| job == "msrv");
    assert_eq!(msrv.iter().map(|(_, v)| v.as_str()).collect::<Vec<_>>(), [rust_version], "MSRV job and rust-version in Cargo.toml");
    assert!(pinned.len() >= 6, "{pinned:?}");
    let version = &pinned[0].1;
    let parts: Vec<&str> = version.split('.').collect();
    assert!(parts.len() == 3 && parts.iter().all(|p| p.parse::<u32>().is_ok()), "not an exact X.Y.Z Rust version: {pinned:?}");
    assert!(pinned.iter().all(|(_, v)| v == version), "every CI and release job uses the same Rust: {pinned:?}");
    assert!(!newer(rust_version, version), "pinned Rust {version} is older than the MSRV {rust_version}");
}

#[test]
fn swift_builds_use_the_pinned_fluidaudio() {
    // Package.swift accepts a range of FluidAudio versions: a stale Package.resolved must fail
    // the build, not be silently resolved again to the newest tag of the day (#254).
    let check = "swift package --force-resolved-versions resolve";
    let makefile = include_str!("../../../../Makefile");
    assert!(makefile.contains(&format!("swift-resolved:\n\tcd audio/StenoAudio && {check}\n")), "Makefile: swift-resolved");
    assert!(
        makefile.contains("ifeq ($(UNAME),Darwin)\nsidecar test-swift: swift-resolved\nendif"),
        "make sidecar (release.yml) skips the check"
    );
    // In CI, before the first `swift build`, which would otherwise re-resolve and rewrite the file.
    let ci = include_str!("../../../../.github/workflows/ci.yml");
    let (checked, built) = (ci.find(check), ci.find("run: swift build"));
    assert!(checked.is_some() && checked < built, "ci.yml: the check runs before swift build");
}

#[test]
fn every_workflow_job_has_a_timeout() {
    // Without `timeout-minutes`, GitHub waits 360 minutes: a hung test, sound server or macOS
    // runner would hold the job (and, on a release, the unfinished draft) for six hours (#241).
    let workflows = [
        ("ci.yml", include_str!("../../../../.github/workflows/ci.yml")),
        ("release.yml", include_str!("../../../../.github/workflows/release.yml")),
        ("contributors.yml", include_str!("../../../../.github/workflows/contributors.yml")),
        ("advisories.yml", include_str!("../../../../.github/workflows/advisories.yml")),
    ];
    // A new workflow is checked too: listed above, or this fails.
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.github/workflows");
    let mut on_disk: Vec<String> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    on_disk.sort();
    let mut listed: Vec<String> = workflows.iter().map(|(name, _)| name.to_string()).collect();
    listed.sort();
    assert_eq!(listed, on_disk, "every workflow file is listed here");
    for (name, workflow) in workflows {
        let mut jobs: Vec<(String, bool)> = Vec::new();
        let lines = workflow.lines().skip_while(|l| *l != "jobs:").skip(1);
        for line in lines {
            // Jobs are the two-space-indented keys under `jobs:`.
            if let Some(job) = line.strip_prefix("  ").and_then(|l| l.strip_suffix(':'))
                && !job.starts_with([' ', '#'])
            {
                jobs.push((job.to_string(), false));
            } else if line.starts_with("    timeout-minutes: ")
                && let Some(last) = jobs.last_mut()
            {
                last.1 = true;
            }
        }
        assert!(!jobs.is_empty(), "{name}: no job found");
        let missing: Vec<&str> = jobs.iter().filter(|(_, timeout)| !timeout).map(|(job, _)| job.as_str()).collect();
        assert!(missing.is_empty(), "{name}: jobs without timeout-minutes: {missing:?}");
    }
}

/// The body of a workflow job: from its two-space-indented key to the next job.
fn workflow_job<'a>(workflow: &'a str, job: &str) -> &'a str {
    let start = workflow.find(&format!("\n  {job}:\n")).unwrap_or_else(|| panic!("no job {job}")) + 1;
    let rest = &workflow[start..];
    // The next line indented by exactly two spaces (not a comment) starts another job.
    let next_job = rest.match_indices("\n  ").map(|(i, _)| i).find(|&i| !rest[i + 3..].starts_with([' ', '#', '\n']));
    &rest[..next_job.unwrap_or(rest.len())]
}

#[test]
fn macos_ci_job_is_cached_and_builds_debug() {
    // macOS minutes are the dearest and this job was the slowest of the workflow: it rebuilt
    // every dependency and FluidAudio from scratch, in the release profile (#252).
    let ci = include_str!("../../../../.github/workflows/ci.yml");
    let macos = workflow_job(ci, "macos");
    assert!(macos.contains("uses: Swatinem/rust-cache@"), "no Rust cache:\n{macos}");
    assert!(macos.contains("cache: npm"), "no npm cache:\n{macos}");
    assert!(macos.contains("uses: actions/cache@") && macos.contains("path: audio/StenoAudio/.build"), "no SwiftPM cache:\n{macos}");
    assert!(macos.contains("make app PROFILE=debug") && !macos.contains("swift build -c release"), "release build:\n{macos}");
    // Every check the job ran is still there.
    for step in ["swift test", "cargo clippy --workspace --all-targets --locked -- -D warnings"] {
        assert!(macos.contains(step), "{step} is gone:\n{macos}");
    }
    // A release is built from a clean slate: no Rust or SwiftPM cache another run could have filled.
    let release = include_str!("../../../../.github/workflows/release.yml");
    assert!(!release.contains("rust-cache") && !release.contains("actions/cache@"), "release.yml restores a build cache");
    // The Makefile's debug profile is the one CI uses, and it reaches every build of `make app`.
    let makefile = include_str!("../../../../Makefile");
    for line in ["swift build -c $(PROFILE)", "cargo build $(CARGO_PROFILE) -p steno-llm", "$(if $(filter debug,$(PROFILE)),--debug,)"] {
        assert!(makefile.contains(line), "Makefile: {line} is gone");
    }
}

#[test]
fn ci_drops_the_sherpa_folder_a_restored_cache_emptied() {
    // rust-cache keeps target/sherpa-onnx-prebuilt's folders without their files, which the
    // build script of sherpa-onnx-sys takes for an unpacked library: a lockfile update that
    // ran it again failed to link (#885). The jobs that link the Linux sidecar remove it first.
    let ci = include_str!("../../../../.github/workflows/ci.yml");
    for job in ["linux", "deb"] {
        let body = workflow_job(ci, job);
        let restored = body.find("uses: Swatinem/rust-cache@").expect(job);
        let dropped = body.find("run: rm -rf target/sherpa-onnx-prebuilt\n").expect(job);
        let built = ["run: make deps", "cargo test"].iter().filter_map(|c| body.find(c)).min().expect(job);
        assert!(restored < dropped && dropped < built, "{job}: restore, then remove, then build:\n{body}");
    }
}

/// Local signing script (`make install` and `install.sh` run it on macOS).
const SIGNING_SCRIPT: &str = include_str!("../../../../scripts/local-signing.sh");

#[test]
fn signing_key_is_never_usable_without_a_prompt() {
    // macOS grants Sténo's permissions to any app with its identifier signed with this key:
    // no program may use the key silently, and install.sh never runs an older script that did.
    assert!(!SIGNING_SCRIPT.contains("-T /usr/bin/codesign") && !SIGNING_SCRIPT.contains("security import \"$TMP/identity.p12\" -A"));
    assert!(INSTALL_SCRIPT.contains("if grep -q -- '-T /usr/bin/codesign' \"$TMP/pkg/local-signing.sh\"; then"));
}

/// Runs the signing script with fake `security` and `tccutil` commands: the keychain is a folder
/// of `<label>` files holding the certificate's hash, and every call is logged.
#[cfg(unix)]
fn run_signing_script(dir: &Path) -> (String, String) {
    use std::os::unix::fs::PermissionsExt;
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let security = r#"#!/bin/sh
echo "security $*" >> "$FAKE_LOG"
case "$1" in
  find-certificate)
    shift; z=; name=
    while [ $# -gt 0 ]; do case "$1" in -c) name=$2; shift ;; -Z) z=1 ;; esac; shift; done
    for f in "$FAKE_KEYCHAIN"/*; do
      [ -f "$f" ] || continue
      label=$(basename "$f")
      case "$label" in *"$name"*) ;; *) continue ;; esac
      [ -n "$z" ] && echo "SHA-1 hash: $(cat "$f")"
      printf 'keychain: "login"\nattributes:\n    "labl"<blob>="%s"\n' "$label"
    done ;;
  delete-identity)
    for f in "$FAKE_KEYCHAIN"/*; do [ "$(cat "$f")" = "$3" ] && rm "$f"; done ;;
  import)
    echo NEWHASH > "$FAKE_KEYCHAIN/Steno Local Signing 2" ;;
esac
exit 0
"#;
    for (name, body) in [("security", security), ("tccutil", "#!/bin/sh\necho \"tccutil $*\" >> \"$FAKE_LOG\"\n")] {
        std::fs::write(bin.join(name), body).unwrap();
        std::fs::set_permissions(bin.join(name), std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let script = dir.join("local-signing.sh");
    std::fs::write(&script, SIGNING_SCRIPT).unwrap();
    let log = dir.join("log");
    let _ = std::fs::remove_file(&log);
    let out = Command::new("sh")
        .arg(&script)
        .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
        .env("HOME", dir)
        .env("FAKE_LOG", &log)
        .env("FAKE_KEYCHAIN", dir.join("keychain"))
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    (String::from_utf8_lossy(&out.stdout).trim().to_string(), std::fs::read_to_string(&log).unwrap_or_default())
}

#[cfg(unix)]
#[test]
fn signing_script_replaces_the_old_identity_once() {
    // The script runs /usr/bin/openssl (present on macOS and Ubuntu): no silent pass without it.
    assert!(Path::new("/usr/bin/openssl").exists(), "this test needs /usr/bin/openssl: sudo apt install openssl");
    let d = tempfile::tempdir().unwrap();
    let keychain = d.path().join("keychain");
    std::fs::create_dir_all(&keychain).unwrap();
    // Identity of an earlier version, which codesign could use without a prompt.
    std::fs::write(keychain.join("Steno Local Signing"), "OLDHASH").unwrap();
    let (id, log) = run_signing_script(d.path());
    assert_eq!(id, "Steno Local Signing 2");
    assert!(log.contains("security delete-identity -Z OLDHASH"), "{log}");
    assert!(log.contains("tccutil reset All app.getsteno.steno"), "{log}");
    let import = log.lines().find(|l| l.starts_with("security import")).unwrap();
    assert!(!import.contains("-T") && !import.contains("-A"), "{import}");
    assert!(!keychain.join("Steno Local Signing").exists());
    // Next install: the new identity is kept, and the permissions are not reset again (its name
    // contains the old one, which a substring lookup would find).
    let (id, log) = run_signing_script(d.path());
    assert_eq!(id, "Steno Local Signing 2");
    assert!(!log.contains("delete-identity") && !log.contains("tccutil") && !log.contains("security import"), "{log}");
}

#[test]
fn prebuilt_offered_only_for_a_blocked_source_build() {
    // Built here, sources blocked, prebuilt usable: offered (after confirmation).
    assert!(prebuilt_fallback(true, true, true));
    // Sources usable: the normal source update, nothing else to offer.
    assert!(!prebuilt_fallback(true, false, true));
    // No source clone: the prebuilt release is already the normal path.
    assert!(!prebuilt_fallback(false, true, true));
    // No prebuilt release for this computer, or its tools are missing.
    assert!(!prebuilt_fallback(true, true, false));
}

#[test]
fn running_app_folder() {
    assert_eq!(app_dir_of(Path::new("/Applications/Steno.app/Contents/MacOS/steno-app")), Some(PathBuf::from("/Applications")));
    assert_eq!(
        app_dir_of(Path::new("/Users/x/Applications/Steno.app/Contents/MacOS/steno-app")),
        Some(PathBuf::from("/Users/x/Applications"))
    );
    assert_eq!(app_dir_of(Path::new("/home/x/.local/bin/steno")), None);
}

#[test]
fn comparaison_des_versions() {
    assert!(newer("0.2.0", "0.1.0"));
    assert!(newer("v1.0.0", "0.9.9"));
    assert!(newer("0.1.10", "0.1.9"));
    assert!(!newer("0.1.0", "0.1.0"));
    assert!(!newer("0.1.0-beta", "0.1.0"));
    assert!(!newer("0.0.9", "0.1"));
    assert!(!newer("0.3.0-rc1", "0.2.2"), "a published pre-release is never offered");
    assert!(newer("0.2.0", "0.2.0-rc1"), "final version after the installed pre-release");
    assert!(!newer("0.1.9", "0.2.0-rc1"));
}

#[test]
fn strict_version_numbers() {
    for v in ["0.2.2", "1.0.0", "10.20.30"] {
        assert!(valid_version(v), "{v}");
    }
    for v in ["0.2", "0.2.2.1", "0.3.0-rc1", "0.2.2+build", "-0.2.2", "0.2.x", "0..2", "v0.2.2", "0.2.2 ", "0.2.2;x", "１.2.3"] {
        assert!(!valid_version(v), "{v:?}");
    }
}

#[test]
fn official_repository() {
    for u in [
        "https://github.com/NakileSolutions/Steno.git",
        "https://github.com/NakileSolutions/Steno",
        "https://github.com/nakilesolutions/steno/",
        "git@github.com:NakileSolutions/Steno.git",
        "ssh://git@github.com/NakileSolutions/Steno.git",
        "https://moi@github.com/NakileSolutions/Steno.git",
        "ssh://git@ssh.github.com:443/NakileSolutions/Steno.git",
        "ssh://git@github.com:22/NakileSolutions/Steno.git",
        "https://github.com/GetSteno/Steno.git",
        "https://github.com/getsteno/steno",
        "git@github.com:GetSteno/Steno.git",
        "ssh://git@ssh.github.com:443/GetSteno/Steno.git",
    ] {
        assert!(official_remote(u), "{u}");
    }
    for u in [
        "https://github.com/autre/Steno.git",
        "https://github.com/NakileSolutions/Steno-fork.git",
        "https://evil.example/NakileSolutions/Steno.git",
        "https://github.com.evil.example/NakileSolutions/Steno.git",
        "git@github.com:NakileSolutions/Steno/../autre.git",
        "https://github.com@evil.example/NakileSolutions/Steno.git",
        "ssh://git@github.com:2222/NakileSolutions/Steno.git",
        "ssh://git@evil.example/NakileSolutions/Steno.git",
        "https://github.com/GetSteno/Steno-Server.git",
        "https://github.com/GetSteno/Steno/../autre.git",
        "/Users/moi/miroir/Steno",
        "",
    ] {
        assert!(!official_remote(u), "{u}");
    }
}

/// A clone of the repository Sténo lived in up to 1.0.1 moves to GetSteno with the same
/// protocol, user, port and suffix (D-010); any other address stays as it is.
#[test]
fn a_clone_of_the_legacy_repository_moves_to_getsteno() {
    for (old, new) in [
        ("https://github.com/NakileSolutions/Steno.git", "https://github.com/GetSteno/Steno.git"),
        ("https://github.com/nakilesolutions/steno/", "https://github.com/GetSteno/Steno/"),
        ("  git@github.com:NakileSolutions/Steno\n", "git@github.com:GetSteno/Steno"),
        ("https://moi@github.com/NakileSolutions/Steno", "https://moi@github.com/GetSteno/Steno"),
        ("ssh://git@ssh.github.com:443/NakileSolutions/Steno.git", "ssh://git@ssh.github.com:443/GetSteno/Steno.git"),
    ] {
        assert_eq!(moved_remote(old).as_deref(), Some(new), "{old}");
        assert!(official_remote(new), "{new}");
    }
    for same in [
        "https://github.com/GetSteno/Steno.git",
        "https://github.com/NakileSolutions/Steno-fork.git",
        "https://evil.example/NakileSolutions/Steno.git",
        "/Users/moi/miroir/Steno",
        "",
    ] {
        assert_eq!(moved_remote(same), None, "{same}");
    }
}

/// A bare repository at `dir` with one commit on `main` and the tag `tag`.
fn bare_with_tag(dir: &Path, tag: &str) {
    let work = dir.with_extension("work");
    let g = |d: &Path, args: &[&str]| {
        let o = test_git(d).args(args).output().unwrap();
        assert!(o.status.success(), "{args:?} : {}", String::from_utf8_lossy(&o.stderr));
    };
    std::fs::create_dir_all(&work).unwrap();
    g(&work, &["init", "-q", "-b", "main"]);
    g(&work, &["-c", "user.email=t@t", "-c", "user.name=t", "-c", "commit.gpgsign=false", "commit", "-q", "--allow-empty", "-m", tag]);
    g(&work, &["tag", tag]);
    g(&work, &["clone", "-q", "--bare", work.to_str().unwrap(), dir.to_str().unwrap()]);
}

/// A clone whose `origin` is `url`; `insteadOf` rules send `https://github.com/<owner>/` and
/// `git@github.com:<owner>/` to the folder `<root>/<owner>/`, which holds `Steno.git` or nothing.
fn clone_following(root: &Path, url: &str) -> PathBuf {
    let clone = root.join("clone");
    std::fs::create_dir_all(&clone).unwrap();
    let g = |args: &[&str]| {
        let o = test_git(&clone).args(args).output().unwrap();
        assert!(o.status.success(), "{args:?} : {}", String::from_utf8_lossy(&o.stderr));
    };
    g(&["init", "-q", "-b", "main"]);
    g(&["remote", "add", "origin", url]);
    // `file:///C:/…` on Windows, `file:///tmp/…` elsewhere.
    let root_url = root.display().to_string().replace('\\', "/");
    let root_url = format!("file://{}{root_url}", if root_url.starts_with('/') { "" } else { "/" });
    for owner in ["NakileSolutions", "GetSteno"] {
        std::fs::create_dir_all(root.join(owner)).unwrap();
        let base = format!("url.{root_url}/{owner}/.insteadOf");
        g(&["config", "--add", &base, &format!("https://github.com/{owner}/")]);
        g(&["config", "--add", &base, &format!("git@github.com:{owner}/")]);
    }
    clone
}

fn tags(dir: &Path) -> String {
    String::from_utf8(test_git(dir).args(["tag", "--list"]).output().unwrap().stdout).unwrap().trim().to_string()
}

fn origin(dir: &Path) -> String {
    git(dir, &["config", "--get", "remote.origin.url"]).unwrap()
}

#[test]
fn an_update_moves_the_legacy_origin_to_getsteno() {
    let d = tempfile::tempdir().unwrap();
    bare_with_tag(&d.path().join("NakileSolutions/Steno.git"), "v1.0.1");
    bare_with_tag(&d.path().join("GetSteno/Steno.git"), "v1.0.2");
    let (old, new) = ("https://github.com/NakileSolutions/Steno.git", "https://github.com/GetSteno/Steno.git");
    let clone = clone_following(d.path(), old);
    let log_path = d.path().join("update.log");
    let mut log = std::fs::File::create(&log_path).unwrap();
    fetch_origin(&clone, &mut log).unwrap();
    assert_eq!(origin(&clone), new);
    assert_eq!(tags(&clone), "v1.0.2", "fetched from the new repository");
    assert!(std::fs::read_to_string(&log_path).unwrap().contains(&format!("origin : {old} → {new}")));
    // Moved once: the next update fetches the new repository directly.
    fetch_origin(&clone, &mut log).unwrap();
    assert_eq!(origin(&clone), new);
}

#[test]
fn before_the_move_the_legacy_origin_is_kept() {
    let d = tempfile::tempdir().unwrap();
    // GetSteno/Steno does not exist yet.
    bare_with_tag(&d.path().join("NakileSolutions/Steno.git"), "v1.0.1");
    let old = "git@github.com:NakileSolutions/Steno.git";
    let clone = clone_following(d.path(), old);
    let log_path = d.path().join("update.log");
    let mut log = std::fs::File::create(&log_path).unwrap();
    fetch_origin(&clone, &mut log).unwrap();
    assert_eq!(origin(&clone), old, "origin put back as it was");
    assert_eq!(tags(&clone), "v1.0.1", "fetched from the legacy repository");
    assert!(std::fs::read_to_string(&log_path).unwrap().contains(&format!("origin reste {old}")));
}

#[test]
fn lecture_de_la_derniere_version() {
    let r = parse_release(r#"{"tag_name":"v0.2.0","html_url":"https://github.com/x/y/releases/tag/v0.2.0","body":"- Nouveautés","published_at":"2026-12-01T10:00:00Z"}"#)
        .unwrap()
        .unwrap();
    assert_eq!(r.tag_name, "v0.2.0");
    assert!(parse_release(r#"{"tag_name":"v0.3.0-rc1","prerelease":true}"#).unwrap().is_none());
    assert!(parse_release("pas du json").is_err());
}

/// The interface only gets a release page that is an https link to this repository's releases.
#[test]
fn only_the_repository_s_release_pages_are_linked() {
    let page = format!("https://github.com/{REPO}/releases/tag/v0.9.0");
    assert_eq!(release_page(&page).as_deref(), Some(page.as_str()));
    let upper = format!("HTTPS://GitHub.com/{REPO}/releases/tag/v0.9.0");
    assert_eq!(release_page(&upper).as_deref(), Some(upper.as_str()));
    let legacy = format!("https://github.com/{LEGACY_REPO}/releases/tag/v1.0.1");
    assert_eq!(release_page(&legacy).as_deref(), Some(legacy.as_str()), "the page of the bridge release (D-010)");
    let base = format!("https://github.com/{REPO}/releases/tag/");
    let at_limit = format!("{base}{}", "9".repeat(MAX_RELEASE_URL_BYTES - base.len()));
    assert_eq!(release_page(&at_limit).as_deref(), Some(at_limit.as_str()));
    for bad in [
        format!("{at_limit}9"),
        format!("http://github.com/{REPO}/releases/tag/v0.9.0"),
        format!("https://github.com.example.test/{REPO}/releases/tag/v0.9.0"),
        format!("https://example.test/{REPO}/releases/tag/v0.9.0"),
        format!("https://user@github.com/{REPO}/releases/tag/v0.9.0"),
        format!("https://github.com:8443/{REPO}/releases/tag/v0.9.0"),
        "https://github.com/someone/else/releases/tag/v0.9.0".to_string(),
        format!("https://github.com/{REPO}/archive/v0.9.0.zip"),
        format!("https://github.com/{REPO}/releases/tag/v0.9.0 x"),
        format!("javascript://github.com/{REPO}/releases/%0Aalert(1)"),
        String::new(),
    ] {
        assert_eq!(release_page(&bad), None, "{bad}");
    }
}

#[test]
fn release_notes_and_date_are_checked_before_they_are_shown() {
    assert_eq!(release_notes("## Nouveautés\r\n- Export\u{1b}[2J\u{0}\n\n").as_deref(), Some("## Nouveautés\n- Export[2J"));
    assert_eq!(release_notes(" \r\n\t"), None);
    let at = "é".repeat(MAX_RELEASE_NOTES_CHARS);
    assert_eq!(release_notes(&at).as_deref(), Some(at.as_str()));
    assert_eq!(release_notes(&format!("{at}é")).as_deref(), Some(at.as_str()), "cut, never refused");
    for kept in ["2026-12-01T10:00:00Z", "2026-12-01T11:00:00+01:00"] {
        assert_eq!(release_date(kept).as_deref(), Some(kept));
    }
    let long = format!("2026-12-01T10:00:00.{}Z", "1".repeat(MAX_RELEASE_DATE_BYTES));
    for bad in ["", "hier", "2026-12-01", "2026-12-01T10:00:00", "2026-12-01T10:00:00Z\n<b>", long.as_str()] {
        assert_eq!(release_date(bad), None, "{bad:?}");
    }
}

#[test]
fn sources_modifiees_ou_autre_branche() {
    // The git checks alone: the build tools installed on this machine play no part.
    let d = tempfile::tempdir().unwrap();
    let g = |args: &[&str]| {
        let o = test_git(d.path()).args(args).output().unwrap();
        assert!(o.status.success(), "{args:?} : {}", String::from_utf8_lossy(&o.stderr));
    };
    g(&["init", "-q", "-b", "main"]);
    g(&["-c", "user.email=t@t", "-c", "user.name=t", "-c", "commit.gpgsign=false", "commit", "-q", "--allow-empty", "-m", "x"]);
    std::fs::write(d.path().join("Makefile"), "all:\n").unwrap();
    assert!(sources_blocker(d.path()).unwrap().contains("origin"), "no remote: install impossible");
    g(&["remote", "add", "origin", "https://github.com/NakileSolutions/Steno.git"]);
    assert!(sources_blocker(d.path()).is_none(), "fichier non suivi : sans effet");
    g(&["add", "Makefile"]);
    assert!(sources_blocker(d.path()).unwrap().contains("modifications locales"));
    g(&["-c", "user.email=t@t", "-c", "user.name=t", "-c", "commit.gpgsign=false", "commit", "-q", "-m", "m"]);
    g(&["checkout", "-q", "-b", "essai"]);
    assert!(sources_blocker(d.path()).unwrap().contains("essai"));
    assert!(install_blocker(None).is_some());
    g(&["checkout", "-q", "main"]);
    g(&["remote", "set-url", "origin", "https://github.com/quelquun/Steno.git"]);
    assert!(sources_blocker(d.path()).unwrap().contains("dépôt officiel"));
    g(&["remote", "set-url", "origin", "https://github.com/NakileSolutions/Steno.git"]);
    assert!(sources_blocker(d.path()).is_none());
}

/// Writes a tag object (raw bytes) into `repo` and points `refs/tags/<name>` at it.
fn write_tag(repo: &Path, name: &str, object: &[u8]) {
    use std::io::Write;
    let mut mk = test_git(repo)
        .args(["hash-object", "-t", "tag", "-w", "--stdin", "--literally"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    mk.stdin.take().unwrap().write_all(object).unwrap();
    let sha = String::from_utf8_lossy(&mk.wait_with_output().unwrap().stdout).trim().to_string();
    assert!(test_git(repo).args(["update-ref", &format!("refs/tags/{name}"), &sha]).status().unwrap().success());
}

/// Tag object `name` on `commit`, signed the way `git tag -s` signs with an SSH key: the
/// signature (namespace `namespace`) of the object so far, appended to it.
fn ssh_signed_tag(commit: &str, name: &str, key: &TestKey, namespace: &str) -> Vec<u8> {
    let payload = format!("object {commit}\ntype commit\ntag {name}\ntagger t <publication@test> 1795000000 +0100\n\nsigné\n");
    format!("{payload}{}", key.sign(namespace, payload.as_bytes())).into_bytes()
}

/// Test repository with tags signed by a throwaway SSH key (signed in Rust: no `ssh-keygen`).
fn signed_repo() -> (tempfile::TempDir, String) {
    let d = tempfile::tempdir().unwrap();
    let key = TestKey::new(1);
    let pubkey = key.public();
    let repo = d.path().join("depot");
    std::fs::create_dir_all(&repo).unwrap();
    let g = |args: &[&str]| {
        let o = test_git(&repo).args(args).output().unwrap();
        assert!(o.status.success(), "{args:?} : {}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    };
    g(&["init", "-q", "-b", "main"]);
    let id = ["-c", "user.email=publication@test", "-c", "user.name=t", "-c", "commit.gpgsign=false", "-c", "tag.gpgsign=false"];
    std::fs::write(repo.join("Cargo.toml"), "[workspace.package]\nversion = \"9.9.9\"\n").unwrap();
    g(&["add", "Cargo.toml"]);
    g(&[&id[..], &["commit", "-q", "-m", "x"]].concat());
    let commit = g(&["rev-parse", "HEAD"]);
    for name in ["v9.9.9", "v0.1.0"] {
        write_tag(&repo, name, &ssh_signed_tag(&commit, name, &key, "git"));
    }
    g(&[&id[..], &["tag", "-a", "v9.9.8", "-m", "annoté sans signature"]].concat());
    g(&[&id[..], &["tag", "v9.9.7"]].concat());
    // Old signed tag (v0.1.0) published again under another name.
    let old = g(&["rev-parse", "refs/tags/v0.1.0"]);
    g(&["update-ref", "refs/tags/v9.9.6", &old]);
    // Fake SSH block in the message, final signature of another type.
    let forged = format!(
        "object {commit}\ntype commit\ntag v9.9.5\ntagger t <publication@test> 1795000000 +0100\n\n\
         -----BEGIN SSH SIGNATURE-----\nZmF1eA==\n-----END SSH SIGNATURE-----\n\
         -----BEGIN PGP SIGNATURE-----\nZmF1eA==\n-----END PGP SIGNATURE-----\n"
    );
    write_tag(&repo, "v9.9.5", forged.as_bytes());
    // Real SSH signature followed by a PGP block: the last block is the signature, refused.
    let good = ssh_signed_tag(&commit, "v9.9.4", &key, "git");
    write_tag(&repo, "v9.9.4", &[&good[..], b"-----BEGIN PGP SIGNATURE-----\nZmF1eA==\n-----END PGP SIGNATURE-----\n"].concat());
    // Signed for checksums (namespace steno-release), not for tags.
    write_tag(&repo, "v9.9.3", &ssh_signed_tag(&commit, "v9.9.3", &key, "steno-release"));
    // Message changed after signing.
    write_tag(
        &repo,
        "v9.9.2",
        &String::from_utf8(ssh_signed_tag(&commit, "v9.9.2", &key, "git")).unwrap().replacen("signé", "signe", 1).into_bytes(),
    );
    // Signed by another key.
    write_tag(&repo, "v9.9.1", &ssh_signed_tag(&commit, "v9.9.1", &TestKey::new(2), "git"));
    // Text after the signature.
    write_tag(&repo, "v9.8.9", &[&ssh_signed_tag(&commit, "v9.8.9", &key, "git")[..], b"after\n"].concat());
    let signers = format!("publication@test namespaces=\"git\" {}", pubkey.trim());
    (d, signers)
}

#[test]
fn tag_signed_by_a_release_key() {
    let (d, signers) = signed_repo();
    let repo = d.path().join("depot");
    let ok = verify_tag(&repo, "v9.9.9", &signers).unwrap();
    assert!(ok.starts_with("Good \"git\" signature for publication@test with ED25519 key SHA256:"), "{ok}");
    for tag in ["v9.9.4", "v9.9.3", "v9.9.2", "v9.9.1", "v9.8.9"] {
        assert!(verify_tag(&repo, tag, &signers).is_err(), "{tag}");
    }
    let only_checksums = signers.replace("namespaces=\"git\"", "namespaces=\"steno-release\"");
    assert!(verify_tag(&repo, "v9.9.9", &only_checksums).unwrap_err().to_string().contains("aucune clé"));
    assert!(verify_tag(&repo, "v9.9.8", &signers).unwrap_err().to_string().contains("signé"));
    assert!(verify_tag(&repo, "v9.9.7", &signers).unwrap_err().to_string().contains("n'est pas signé"));
    assert!(verify_tag(&repo, "v9.9.9", RELEASE_SIGNERS).is_err(), "key unknown to Sténo: refused");
    assert!(verify_tag(&repo, "v0.0.0", &signers).is_err());
    let e = verify_tag(&repo, "v9.9.6", &signers).unwrap_err().to_string();
    assert!(e.contains("renommé"), "old signed tag published again under another name: {e}");
    assert!(verify_tag(&repo, "v9.9.5", &signers).is_err(), "faux bloc SSH, signature finale PGP");
}

#[test]
fn real_version_tag_verified() {
    // The embedded key against a real published tag. A clone has the tags; CI fetches this one
    // (ci.yml), and so must a clone made without tags.
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    assert_eq!(
        git(&root, &["cat-file", "-t", "refs/tags/v0.2.2"]).ok().as_deref(),
        Some("tag"),
        "the release tag v0.2.2 is missing from this clone: git fetch --no-tags origin tag v0.2.2"
    );
    if let Err(e) = verify_tag(&root, "v0.2.2", RELEASE_SIGNERS) {
        panic!("{e:#}");
    }
}

#[test]
fn macos_app_is_signed_with_the_hardened_runtime() {
    // Without it, any program of the user could inject code into Steno.app and use its
    // permissions (#900). Every place that signs the app asks for it, with the entitlements.
    let entitlements = include_str!("../../../../app/src-tauri/macos/Steno.entitlements");
    let keys: Vec<&str> = entitlements.lines().filter_map(|l| l.trim().strip_prefix("<key>")?.strip_suffix("</key>")).collect();
    assert_eq!(keys, ["com.apple.security.device.audio-input", "com.apple.security.personal-information.calendars"]);
    let makefile = include_str!("../../../../Makefile");
    assert!(makefile.contains("CODESIGN_HARDENED := --options runtime --entitlements app/src-tauri/macos/Steno.entitlements"));
    let signs: Vec<&str> = makefile.lines().filter(|l| l.contains("codesign --force")).collect();
    assert!(!signs.is_empty() && signs.iter().all(|l| l.contains("$(CODESIGN_HARDENED)")), "{signs:?}");
    assert!(INSTALL_SCRIPT.contains(r#"set -- --options runtime --entitlements "$TMP/pkg/Steno.entitlements""#));
    let signs: Vec<&str> = INSTALL_SCRIPT.lines().filter(|l| l.contains("codesign --force")).collect();
    assert!(!signs.is_empty() && signs.iter().all(|l| l.contains(r#""$@""#)), "{signs:?}");
    // The package carries the entitlements the installer signs with.
    let release = include_str!("../../../../.github/workflows/release.yml");
    assert!(release.contains("cp app/src-tauri/macos/Steno.entitlements dist/pkg/"));
    assert!(release.contains("steno local-signing.sh Steno.entitlements LICENSE NOTICE.md"));
}

#[test]
fn release_key_fingerprint() {
    for namespace in ["git", "steno-release"] {
        assert_eq!(sshsig::allowed_fingerprints(RELEASE_SIGNERS, namespace), ["SHA256:cVy45Aj++geRYY+SECDc0QWkd3WQQ6H+nBMPjKV9+PY"]);
    }
    assert!(sshsig::allowed_fingerprints("# comment only\n", "git").is_empty());
}

#[test]
fn version_commit_checked() {
    let (d, _) = signed_repo();
    let repo = d.path().join("depot");
    let g = |args: &[&str]| {
        let o = test_git(&repo).args(args).output().unwrap();
        assert!(o.status.success(), "{args:?}");
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    };
    let oid = g(&["rev-parse", "HEAD"]);
    // No remote main: refused.
    assert!(check_release_commit(&repo, "9.9.9", &oid, false).unwrap_err().to_string().contains("main"));
    g(&["update-ref", "refs/remotes/origin/main", &oid]);
    // Already on this commit: neither a downgrade nor an endless rebuild.
    assert!(check_release_commit(&repo, "9.9.9", &oid, false).unwrap_err().to_string().contains("déjà"));
    // Unless the build of this very commit did not finish: it may be built again.
    assert!(check_release_commit(&repo, "9.9.9", &oid, true).is_ok());
    assert!(check_release_commit(&repo, "9.9.8", &oid, true).unwrap_err().to_string().contains("version"));
    g(&["checkout", "-q", "--orphan", "autre"]);
    g(&["-c", "user.email=t@t", "-c", "user.name=t", "-c", "commit.gpgsign=false", "commit", "-q", "--allow-empty", "-m", "y"]);
    assert!(check_release_commit(&repo, "9.9.9", &oid, false).is_ok());
    assert!(
        check_release_commit(&repo, "9.9.8", &oid, false).unwrap_err().to_string().contains("version"),
        "Cargo.toml at another version"
    );
    // A `version = …` line outside [workspace.package] does not count.
    std::fs::write(repo.join("Cargo.toml"), "[workspace.package]\nversion = \"1.0.0\"\n[dependencies.x]\nversion = \"9.9.7\"\n").unwrap();
    g(&["add", "Cargo.toml"]);
    g(&["-c", "user.email=t@t", "-c", "user.name=t", "-c", "commit.gpgsign=false", "commit", "-q", "-m", "z"]);
    let other = g(&["rev-parse", "HEAD"]);
    g(&["update-ref", "refs/remotes/origin/main", &other]);
    g(&["checkout", "-q", "--orphan", "encore"]);
    g(&["-c", "user.email=t@t", "-c", "user.name=t", "-c", "commit.gpgsign=false", "commit", "-q", "--allow-empty", "-m", "w"]);
    assert!(check_release_commit(&repo, "9.9.7", &other, false).is_err());
    // Sources past the release commit: an unfinished build does not allow going back to it.
    g(&["checkout", "-q", "--detach", &other]);
    g(&["-c", "user.email=t@t", "-c", "user.name=t", "-c", "commit.gpgsign=false", "commit", "-q", "--allow-empty", "-m", "v"]);
    assert!(check_release_commit(&repo, "1.0.0", &other, true).unwrap_err().to_string().contains("déjà"));
    g(&["checkout", "-q", "encore"]);
    assert!(check_release_commit(&repo, "1.0.0", &other, false).is_ok());
}

#[test]
fn retry_after_a_failed_build_builds_the_release_again() {
    let d = tempfile::tempdir().unwrap();
    let repo = d.path().join("depot");
    std::fs::create_dir_all(&repo).unwrap();
    let g = |args: &[&str]| {
        let o = test_git(&repo).args(args).output().unwrap();
        assert!(o.status.success(), "{args:?} : {}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    };
    let commit = |msg: &str| g(&["-c", "user.email=t@t", "-c", "user.name=t", "-c", "commit.gpgsign=false", "commit", "-q", "-m", msg]);
    g(&["init", "-q", "-b", "main"]);
    // `make install` fails until the file `ok` exists next to the clone (a full disk, freed later).
    std::fs::write(repo.join("Makefile"), "install:\n\ttest -f ../ok\n").unwrap();
    std::fs::write(repo.join("Cargo.toml"), "[workspace.package]\nversion = \"9.9.8\"\n").unwrap();
    g(&["add", "Makefile", "Cargo.toml"]);
    commit("9.9.8");
    let old = g(&["rev-parse", "HEAD"]);
    std::fs::write(repo.join("Cargo.toml"), "[workspace.package]\nversion = \"9.9.9\"\n").unwrap();
    g(&["add", "Cargo.toml"]);
    commit("9.9.9");
    let oid = g(&["rev-parse", "HEAD"]);
    g(&["update-ref", "refs/remotes/origin/main", &oid]);
    g(&["reset", "-q", "--hard", &old]);
    let log = d.path().join("update.log");
    let mut f = std::fs::File::create(&log).unwrap();

    let e = build_release(&repo, "v9.9.9", &oid, &mut f, &log).unwrap_err().to_string();
    assert!(e.contains("make install"), "{e}");
    assert_eq!(g(&["rev-parse", "HEAD"]), oid, "the clone stays on the release commit");
    // The cause is fixed: the retry builds the same release instead of being refused.
    std::fs::write(d.path().join("ok"), "").unwrap();
    build_release(&repo, "v9.9.9", &oid, &mut f, &log).unwrap();
    assert!(std::fs::read_to_string(&log).unwrap().contains("did not finish"));
    // Once built, the same version is not rebuilt.
    let e = build_release(&repo, "v9.9.9", &oid, &mut f, &log).unwrap_err().to_string();
    assert!(e.contains("déjà"), "{e}");

    // Detached sources: same on retry.
    std::fs::remove_file(d.path().join("ok")).unwrap();
    g(&["checkout", "-q", "--detach", &old]);
    assert!(build_release(&repo, "v9.9.9", &oid, &mut f, &log).is_err());
    std::fs::write(d.path().join("ok"), "").unwrap();
    build_release(&repo, "v9.9.9", &oid, &mut f, &log).unwrap();
    assert_eq!(g(&["rev-parse", "HEAD"]), oid);
}

#[tokio::test]
async fn refused_install_does_not_stay_stuck() {
    let core = crate::core::Core::new(crate::Db::open_in_memory().unwrap(), Default::default()).unwrap();
    let inner = core.inner.clone();
    {
        let mut u = inner.update.lock().unwrap();
        u.latest = Some("9.9.9".into());
        u.available = true;
        u.state = "idle".into();
        u.message = None;
    }
    let m = crate::model::Meeting {
        id: "m".into(),
        title: None,
        title_source: None,
        started_at: crate::now_iso(),
        ended_at: None,
        status: "live".into(),
        confidential: false,
        agent_provider: None,
        agent_session_id: None,
        correlation: None,
        call_app: None,
        project_id: None,
    };
    inner.db.insert_meeting(&m).unwrap();
    let e = install(inner.clone(), false).await.unwrap_err().to_string();
    assert!(e.contains("réunion est en cours"), "{e}");
    let st = inner.update_status();
    assert_eq!(st.state, "idle", "state restored after the refusal");
    assert_eq!(st.message, None);
    inner.update.lock().unwrap().state = "installing".into();
    assert!(install(inner.clone(), false).await.unwrap_err().to_string().contains("déjà en cours"));
    {
        let mut u = inner.update.lock().unwrap();
        u.state = "idle".into();
        u.latest = Some("9.9.9-rc1".into());
    }
    assert!(install(inner.clone(), false).await.unwrap_err().to_string().contains("version invalide"));
    assert_eq!(inner.update_status().state, "idle");
    core.shutdown();
}

fn release(tag: &str) -> Release {
    Release {
        tag_name: tag.into(),
        html_url: Some(format!("https://github.com/{REPO}/releases/tag/{tag}")),
        body: Some("Notes".into()),
        published_at: Some("2026-11-30T09:00:00Z".into()),
        draft: false,
        prerelease: false,
    }
}

/// An update installed and waiting for a restart (as `install` leaves it).
fn installed(inner: &Inner, version: &str) -> Option<String> {
    let message = Some(format!("Sténo {version} est installé : redémarrez pour l'utiliser."));
    let mut u = inner.update.lock().unwrap();
    u.latest = Some(version.into());
    u.available = true;
    u.can_install = true;
    u.state = "installed".into();
    u.message = message.clone();
    message
}

#[tokio::test]
async fn check_after_install_keeps_restart_and_installs_nothing() {
    let core = crate::core::Core::new(crate::Db::open_in_memory().unwrap(), Default::default()).unwrap();
    let inner = core.inner.clone();
    let message = installed(&inner, "9.9.9");
    assert!(start_check(&inner));
    assert_eq!(inner.update_status().state, "installed", "\"Restart\" stays offered during the check");
    let st = finish_check(&inner, Ok(Some(release("v9.9.9"))), InstallHere::now()).unwrap();
    assert_eq!(st.state, "installed", "\"Restart\" stays offered after the check");
    assert_eq!(st.message, message);
    assert!(st.available, "the running binary is still the old version");
    assert!(st.checked_at.is_some());
    assert!(!auto_install_due(&st), "the periodic check does not install the same version again");

    // A newer version published before the restart: restarting is still what to do first.
    assert!(start_check(&inner));
    let st = finish_check(&inner, Ok(Some(release("v9.9.10"))), InstallHere::now()).unwrap();
    assert_eq!((st.state.as_str(), st.latest.as_deref()), ("installed", Some("9.9.10")));
    assert!(!auto_install_due(&st));
    core.shutdown();
}

#[tokio::test]
async fn failed_check_after_install_keeps_restart() {
    let core = crate::core::Core::new(crate::Db::open_in_memory().unwrap(), Default::default()).unwrap();
    let inner = core.inner.clone();
    let message = installed(&inner, "9.9.9");
    assert!(start_check(&inner));
    assert!(finish_check(&inner, Err(anyhow::anyhow!("GitHub injoignable")), InstallHere::now()).is_err());
    let st = inner.update_status();
    assert_eq!(st.state, "installed", "a network failure does not hide \"Restart\"");
    assert_eq!(st.message, message);
    // And the next successful check does not fall back to "idle" either.
    assert!(start_check(&inner));
    let st = finish_check(&inner, Ok(Some(release("v9.9.9"))), InstallHere::now()).unwrap();
    assert_eq!(st.state, "installed");
    assert!(!auto_install_due(&st));
    core.shutdown();
}

#[tokio::test]
async fn check_without_install_offers_the_new_version() {
    let core = crate::core::Core::new(crate::Db::open_in_memory().unwrap(), Default::default()).unwrap();
    let inner = core.inner.clone();
    assert!(start_check(&inner));
    assert_eq!(inner.update_status().state, "checking");
    let st = finish_check(&inner, Ok(Some(release("v9.9.9"))), InstallHere::now()).unwrap();
    assert_eq!((st.state.as_str(), st.latest.as_deref(), st.available), ("idle", Some("9.9.9"), true));
    assert_eq!(auto_install_due(&st), st.can_install, "installed automatically when this computer can");
    // An install in progress is left alone.
    inner.update.lock().unwrap().state = "installing".into();
    assert!(!start_check(&inner));
    core.shutdown();
}

// ------------------------------------------------------------------ Windows (issue #971)

/// The Windows first-install script (`scripts/install.ps1`).
const INSTALL_PS1: &str = include_str!("../../../../scripts/install.ps1");

#[test]
fn windows_install_script_carries_the_release_keys_and_names_the_release_asset() {
    let keys: Vec<&str> = RELEASE_SIGNERS.lines().filter(|l| !l.trim().is_empty() && !l.starts_with('#')).collect();
    let value = INSTALL_PS1.split("\n$ReleaseSigners = '").nth(1).and_then(|r| r.split('\'').next()).expect("no $ReleaseSigners");
    assert_eq!(value.lines().collect::<Vec<_>>(), keys, "update $ReleaseSigners in scripts/install.ps1");
    assert!(INSTALL_PS1.contains("\"Steno-$Value-windows-x64-setup.exe\""), "install.ps1 and the core name the installer alike");
    assert_eq!(windows::installer_name("1.2.3"), "Steno-1.2.3-windows-x64-setup.exe");
    // Windows PowerShell 5.1 reads a script without a byte order mark in the system code page.
    assert!(INSTALL_PS1.is_ascii(), "install.ps1 must stay ASCII");
    assert!(INSTALL_PS1.contains("$Value -match '^[0-9]+\\.[0-9]+\\.[0-9]+$'"), "install.ps1 accepts X.Y.Z only");
    for needle in ["-Y verify", "-n $Namespace", "$Namespace = 'steno-release'", "SHA256SUMS.sig", "does not match the signed SHA256SUMS"] {
        assert!(INSTALL_PS1.contains(needle), "install.ps1 no longer contains {needle}");
    }
}

#[test]
fn windows_installer_is_per_user_unsigned_and_bootstraps_webview2() {
    // D-005: no Authenticode signing for now; the hash and SHA256SUMS.sig checks protect it.
    let text = include_str!("../../../../app/src-tauri/tauri.windows.conf.json");
    let conf: serde_json::Value = serde_json::from_str(text).unwrap();
    let bundle = &conf["bundle"];
    assert_eq!(bundle["targets"], serde_json::json!(["nsis"]));
    let windows = &bundle["windows"];
    assert_eq!(windows["nsis"]["installMode"], "currentUser", "per user, no administrator prompt");
    assert_eq!(windows["webviewInstallMode"]["type"], "downloadBootstrapper");
    assert_eq!(windows["allowDowngrades"], false, "an older installer never replaces a newer version silently");
    assert!(!text.contains("signCommand") && !text.contains("certificateThumbprint"), "D-005: unsigned preview");
    // The sidecars are bundled as `binaries/<name>-<triple>.exe`, from the main configuration.
    assert!(bundle.get("externalBin").is_none(), "the sidecars come from tauri.conf.json");
    // The programs never go to the data folder (%LOCALAPPDATA%\Steno, `paths::home`): an
    // uninstall or a failed update must not work there.
    assert_eq!(windows["nsis"]["installerHooks"], "windows/installer-hooks.nsh");
    let hooks = include_str!("../../../../app/src-tauri/windows/installer-hooks.nsh");
    assert!(hooks.is_ascii());
    assert!(hooks.contains("!macro NSIS_HOOK_PREINSTALL\n  ${If} $INSTDIR == \"$LOCALAPPDATA\\${PRODUCTNAME}\"\n"), "{hooks}");
    assert!(hooks.contains("StrCpy $INSTDIR \"$LOCALAPPDATA\\Programs\\${PRODUCTNAME}\"\n    SetOutPath $INSTDIR\n"), "{hooks}");
    let product: serde_json::Value = serde_json::from_str(include_str!("../../../../app/src-tauri/tauri.conf.json")).unwrap();
    assert_eq!(product["productName"], "Steno", "PRODUCTNAME names the data folder the hook keeps the programs out of");
    let release = include_str!("../../../../.github/workflows/release.yml");
    let smoke = workflow_job(release, "windows");
    assert!(smoke.contains("DIR=\"$LOCAL/Programs/Steno\"") && smoke.contains("the silent uninstall touched the data folder"), "{smoke}");
}

/// Runs `Assert-Release` of `scripts/install.ps1` (dot-sourced) on `work`, trying the ssh-keygen
/// programs `candidates`. Returns its success and its output; `None` without PowerShell.
fn run_install_ps1(work: &Path, signers: &str, file: &str, candidates: &[PathBuf]) -> Option<(bool, String)> {
    let shell = ["pwsh", "powershell"].into_iter().find_map(|s| crate::paths::resolve_program(s).ok())?;
    let script = work.join("install.ps1");
    std::fs::write(&script, INSTALL_PS1).unwrap();
    let list: Vec<String> = candidates.iter().map(|c| c.display().to_string()).collect();
    let command = ". $env:T_SCRIPT; try { $exe = Assert-Release @($env:T_CANDIDATES -split '\\|' | Where-Object { $_ }) $env:T_SIGNERS $env:T_WORK $env:T_FILE; Write-Output \"verified with $exe\" } catch { Write-Output $_.Exception.Message; exit 3 }";
    let out = Command::new(shell)
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", command])
        .env("T_SCRIPT", &script)
        .env("T_CANDIDATES", list.join("|"))
        .env("T_SIGNERS", signers)
        .env("T_WORK", work)
        .env("T_FILE", file)
        .output()
        .unwrap();
    Some((out.status.success(), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))))
}

/// A fake `ssh-keygen` that prints `output` and exits with `code`, whatever it is asked.
fn fake_ssh_keygen(dir: &Path, name: &str, output: &str, code: u8) -> PathBuf {
    if cfg!(windows) {
        let path = dir.join(format!("{name}.cmd"));
        std::fs::write(&path, format!("@echo off\r\necho {output}\r\nexit /b {code}\r\n")).unwrap();
        path
    } else {
        let path = dir.join(name);
        std::fs::write(&path, format!("#!/bin/sh\necho '{output}'\nexit {code}\n")).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        path
    }
}

#[test]
fn windows_install_script_verifies_before_installing() {
    use sha2::Digest;
    // Runs wherever PowerShell is (the Windows and Ubuntu runners have it); required on Windows.
    let probe = tempfile::tempdir().unwrap();
    let has_powershell = run_install_ps1(probe.path(), "", "x", &[]).is_some();
    assert!(has_powershell || !cfg!(windows), "PowerShell is missing");
    if !has_powershell {
        tracing::warn!("skipped: no PowerShell (pwsh) on this machine");
        return;
    }
    let ssh_keygen = crate::paths::resolve_program("ssh-keygen").expect("this test needs ssh-keygen (OpenSSH)");
    let (key, stranger) = (TestKey::new(7), TestKey::new(8));
    let signers = format!("# throwaway test key\nrelease@test namespaces=\"git,steno-release\" {}", key.public());
    let file = "Steno-9.9.9-windows-x64-setup.exe";
    // A release folder: the installer, SHA256SUMS listing it as `listed`, signed by `by`.
    let release = |installer: &[u8], listed: &str, by: &TestKey| {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join(file), installer).unwrap();
        let hash: String = sha2::Sha256::digest(installer).iter().map(|b| format!("{b:02x}")).collect();
        let sums = format!("{}  steno_9.9.9_amd64.deb\n{hash}  {listed}\n", "0".repeat(64));
        std::fs::write(d.path().join("SHA256SUMS"), &sums).unwrap();
        std::fs::write(d.path().join("SHA256SUMS.sig"), by.sign("steno-release", sums.as_bytes())).unwrap();
        d
    };
    let check = |d: &tempfile::TempDir, candidates: &[PathBuf], ok: bool, why: &str| {
        let (success, out) = run_install_ps1(d.path(), &signers, file, candidates).unwrap();
        assert_eq!(success, ok, "{out}");
        assert!(out.contains(why), "expected \"{why}\":\n{out}");
    };
    let real = std::slice::from_ref(&ssh_keygen);

    let good = release(b"installer", file, &key);
    check(&good, real, true, "verified with");
    // Installer replaced after signing.
    std::fs::write(good.path().join(file), b"something else").unwrap();
    check(&good, real, false, "does not match the signed SHA256SUMS");
    // Signed by a key the script does not carry.
    check(&release(b"installer", file, &stranger), real, false, "SHA256SUMS is not signed by the release key");
    // Not listed (another version's installer).
    check(&release(b"installer", "Steno-9.9.8-windows-x64-setup.exe", &key), real, false, "is not listed once");
    // No ssh-keygen: refused, saying how to get one.
    check(&release(b"installer", file, &key), &[], false, "OpenSSH Client");
    // A tool that accepts anything is never trusted; one too old to verify is reported.
    let tools = tempfile::tempdir().unwrap();
    let yes = fake_ssh_keygen(tools.path(), "always-yes", "Good signature", 0);
    check(&release(b"installer", file, &key), &[yes], false, "cannot be trusted");
    let old = fake_ssh_keygen(tools.path(), "too-old", "unknown option -- Y", 1);
    check(&release(b"installer", file, &key), std::slice::from_ref(&old), false, "OpenSSH 8.1 or later");
    // The first tool that verifies for real is used.
    check(&release(b"installer", file, &key), &[old, ssh_keygen], true, "verified with");
}
