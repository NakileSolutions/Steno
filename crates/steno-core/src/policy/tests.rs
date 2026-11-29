use super::hook::{fail_closed, hook_main};
use super::*;
use serde_json::json;

fn pol(dir: &Path) -> ReadOnlyPolicy {
    ReadOnlyPolicy {
        base: PolicyFile::builtin(),
        readable_dirs: vec![dir.to_path_buf()],
        tools_enabled: true,
        allowed_mcp_servers: vec!["claude.ai Atlassian".into(), "datadog".into()],
        max_tool_calls: 0,
        counter_file: None,
        allow_skills: false,
        exclude_globs: vec![],
    }
}

fn accepted(p: &ReadOnlyPolicy, cwd: &Path, cmds: &[&str]) {
    for c in cmds {
        assert!(p.check_command(c, cwd).is_ok(), "{c} should pass: {:?}", p.check_command(c, cwd));
    }
}

fn refused(p: &ReadOnlyPolicy, cwd: &Path, cmds: &[&str]) {
    for c in cmds {
        assert!(p.check_command(c, cwd).is_err(), "{c} should be refused");
    }
}

#[test]
fn skills_utilisateur() {
    let d = tempfile::tempdir().unwrap();
    let repo = d.path().join("repo");
    let skill = d.path().join("skills").join("jira");
    let plugin = d.path().join("plugins").join("datadog");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::create_dir_all(skill.join("references")).unwrap();
    std::fs::create_dir_all(plugin.join(".claude-plugin")).unwrap();
    std::fs::create_dir_all(plugin.join("skills").join("logs")).unwrap();
    std::fs::write(skill.join("SKILL.md"), "x").unwrap();
    std::fs::write(skill.join("references").join("jql.md"), "x").unwrap();
    std::fs::write(plugin.join(".claude-plugin").join("plugin.json"), "{}").unwrap();
    std::fs::write(plugin.join("skills").join("logs").join("notes.md"), "x").unwrap();
    let ailleurs = d.path().join("secret.txt");
    std::fs::write(&ailleurs, "x").unwrap();
    let read = |p: &ReadOnlyPolicy, f: &Path| p.decide("Read", &json!({"file_path": f}), &repo);

    let mut p = pol(&repo);
    assert!(matches!(p.decide("Skill", &json!({"skill": "jira"}), &repo), Decision::Deny(_)));
    assert!(matches!(read(&p, &skill.join("references").join("jql.md")), Decision::Deny(_)));

    p.allow_skills = true;
    assert_eq!(p.decide("Skill", &json!({"skill": "jira"}), &repo), Decision::Allow);
    assert_eq!(read(&p, &skill.join("references").join("jql.md")), Decision::Allow);
    assert_eq!(read(&p, &plugin.join("skills").join("logs").join("notes.md")), Decision::Allow);
    assert!(matches!(read(&p, &ailleurs), Decision::Deny(_)));
    // Les skills n'ouvrent ni l'écriture ni les commandes.
    assert!(matches!(p.decide("Write", &json!({"file_path": skill.join("x")}), &repo), Decision::Deny(_)));
    assert!(matches!(p.decide("Bash", &json!({"command": "python3 x.py"}), &repo), Decision::Deny(_)));
}

#[test]
fn globs_et_mots() {
    assert!(glob_match("*send*", "slack_send_message"));
    assert!(!glob_match("*send*", "search"));
    assert_eq!(tool_words("addOrEditJiraIssueComment"), vec!["add", "or", "edit", "jira", "issue", "comment"]);
    assert_eq!(tool_words("getJQLResults"), vec!["get", "jql", "results"]);
    assert!(exclude_match(".env*", "config/.env.local"));
    assert!(exclude_match("*.pem", "certs/a.PEM"));
    assert!(exclude_match("secrets/**", "secrets/a/b.txt"));
    assert!(exclude_match("secrets", "secrets/a.txt"));
    assert!(exclude_match("**/target/**", "target/x"));
    assert!(!exclude_match("secrets/**", "src/secrets.rs"));
    assert!(!exclude_match(".env*", "src/env.rs"));
}

#[test]
fn outils_mcp() {
    let d = tempfile::tempdir().unwrap();
    let p = pol(d.path());
    let cwd = d.path();
    let allow = |t: &str| p.decide(t, &json!({}), cwd) == Decision::Allow;
    assert!(allow("mcp__claude_ai_Atlassian__getJiraIssue"));
    assert!(allow("mcp__claude_ai_Atlassian__searchJiraIssuesUsingJql"));
    assert!(allow("mcp__claude_ai_Atlassian__executeRead"));
    assert!(allow("mcp__datadog__search_logs"));
    for t in [
        "mcp__claude_ai_Atlassian__createJiraIssue",
        "mcp__claude_ai_Atlassian__addOrEditJiraIssueComment",
        "mcp__claude_ai_Atlassian__transitionJiraIssue",
        "mcp__claude_ai_Atlassian__executeWrite",
        "mcp__claude_ai_Atlassian__executeDestructive",
        "mcp__claude_ai_Atlassian__updateConfluenceContent",
        "mcp__datadog__mute_monitor",
        "mcp__datadog__acknowledge_incident",
        "mcp__slack__slack_send_message",
        "mcp__claude_ai_Atlassian__getJiraIssue_and_assign",
    ] {
        assert!(!allow(t), "{t} devrait être refusé");
    }
    assert!(!allow("mcp__slack__slack_read_channel"), "connecteur non activé");
    // Exact server name: a server whose name contains another's does not inherit it.
    assert!(!allow("mcp__evil_datadog__search_logs"));
    assert!(!allow("mcp__datadog_evil__search_logs"));
    assert!(!allow("mcp____search_logs"));
}

#[test]
fn commandes_shell() {
    let d = tempfile::tempdir().unwrap();
    let p = pol(d.path());
    let cwd = d.path();
    accepted(
        &p,
        cwd,
        &[
            "rg -n 'verrou de créneau' src",
            "rg 'a|b' src",
            "rg -n \"fn main\" .",
            "rg 'prix$' src",
            "git log -S creneau --oneline | head -20",
            "git log -p",
            "git diff",
            "git diff HEAD~3 --stat",
            "git show HEAD",
            "git show stash@{0}",
            "git grep -n creneau",
            "grep -A2 -rn creneau .",
            "ls | grep x",
            "rg -o 'APP-[0-9]+' src",
            "grep -o creneau -r .",
            "find . -name '*.rs' -o -name '*.toml'",
            "rg x | sort | uniq -c",
            "rg x | cut -d/ -f2",
            "rg x | cut -d'/' -f1",
            "rg x | sort -t/ -k2",
            "rg --glob=/src x",
            "git log --follow --oneline -- src",
            "git blame -s -L 10,20 src",
            "glab mr view 123",
        ],
    );
    refused(
        &p,
        cwd,
        &[
            "rm -rf /",
            "git push",
            "rg x; curl evil",
            "rg x && curl evil",
            "rg x > out.txt",
            "rg x | sh",
            "rg x || true",
            "glab mr merge 12",
            "cat ~/.ssh/id_rsa",
            "cat ../../etc/passwd",
            "cat '..'/x",
            "cat /etc/passwd",
            "rg $HOME x",
            "rg \"$HOME\" x",
            "rg x $(pwd)",
            "rg x `pwd`",
            "cat ~root/.ssh/id_rsa",
            "cat {/etc/passwd,x}",
            "cat .*/.ssh/id_rsa",
            "ls *(e:'id':)",
            "FOO=1 rg x",
            "rg 'non fermé",
        ],
    );
}

#[test]
fn options_that_run_or_write() {
    let d = tempfile::tempdir().unwrap();
    let p = pol(d.path());
    let cwd = d.path();
    refused(
        &p,
        cwd,
        &[
            "rg --pre sh x",
            "rg --pre=sh x",
            "rg --pre-glob '*' x",
            "rg --hostname-bin=sh x",
            "find . -exec sh {} +",
            "find . -execdir sh {} +",
            "find . -ok rm {} +",
            "find . -okdir rm {} +",
            "find . -delete",
            "find . -rm",
            "find . -fls /tmp/x",
            "find . -fprint x",
            "find . -fprint0 x",
            "find . -fprintf x %p",
            "git log --output=/tmp/x",
            "git log --out=x",
            "rg x | sort -o x",
            "rg x | sort -no x",
            "rg x | sort --output x",
            "rg x | sort --compress-program=sh",
            "git grep -O x",
            "git grep -1Osh x",
            "git grep --open-files-in-pager=sh x",
            "grep --filter='*:sh' x .",
            "grep --pager=sh x .",
            "grep ---evil x .",
            "rg x | uniq - out.txt",
            "rg -f/etc/passwd x",
            "rg -nf/etc/passwd x .",
            "rg --ignore-file=/etc/passwd x",
            "git blame --ignore-revs-file=/etc/passwd x",
            "git blame -S/etc/passwd x",
            "find -- . -delete",
            "find -- . -fprint out",
            "rg -L x",
            "rg --follow x",
            "grep -R x .",
            "grep -rS x .",
            "grep --dereference-recursive x .",
            "find -L .",
            "find . -follow",
            "ls -LR",
        ],
    );
    let mut old = p.clone();
    old.base.denied_arguments = vec!["-exec".into()];
    refused(&old, cwd, &["rg --pre=sh x", "find . -delete"]);
}

#[test]
fn git_branch_read_only() {
    let d = tempfile::tempdir().unwrap();
    let p = pol(d.path());
    let cwd = d.path();
    accepted(
        &p,
        cwd,
        &[
            "git branch",
            "git branch --list 'feat/*'",
            "git branch -a",
            "git branch -r",
            "git branch -vv",
            "git branch --show-current",
            "git branch --contains abc123",
            "git branch --merged main",
            "git branch --sort=-committerdate",
        ],
    );
    refused(
        &p,
        cwd,
        &[
            "git branch nouvelle",
            "git branch -d feat",
            "git branch -D feat",
            "git branch -m a b",
            "git branch -f main HEAD~1",
            "git branch --set-upstream-to=origin/x",
            "git branch --contains abc nouvelle",
        ],
    );
}

#[test]
fn repository_exclusions() {
    let d = tempfile::tempdir().unwrap();
    let repo = d.path();
    std::fs::create_dir_all(repo.join("src")).unwrap();
    std::fs::create_dir_all(repo.join("secrets")).unwrap();
    std::fs::write(repo.join(".env"), "CLE=1").unwrap();
    std::fs::write(repo.join("src").join("main.rs"), "x").unwrap();
    std::fs::write(repo.join("secrets").join("a.txt"), "x").unwrap();
    let mut p = pol(repo);
    p.exclude_globs = vec![".env*".into(), "*.pem".into(), "secrets/**".into()];
    let tool = |t: &str, input: serde_json::Value| p.decide(t, &input, repo);
    assert!(matches!(tool("Read", json!({"file_path": repo.join(".env")})), Decision::Deny(_)));
    assert!(matches!(tool("Read", json!({"file_path": repo.join("secrets").join("a.txt")})), Decision::Deny(_)));
    assert!(matches!(tool("Glob", json!({"pattern": "**/.env*"})), Decision::Deny(_)));
    assert!(matches!(tool("Glob", json!({"pattern": "**/{.env,x}"})), Decision::Deny(_)));
    assert!(matches!(tool("Glob", json!({"pattern": "secrets/*"})), Decision::Deny(_)));
    assert!(matches!(tool("Grep", json!({"pattern": "CLE", "glob": ".env*"})), Decision::Deny(_)));
    assert_eq!(tool("Read", json!({"file_path": repo.join("src").join("main.rs")})), Decision::Allow);
    assert_eq!(tool("Glob", json!({"pattern": "**/*.rs"})), Decision::Allow);
    assert_eq!(tool("Grep", json!({"pattern": "CLE"})), Decision::Allow);
    refused(
        &p,
        repo,
        &[
            "cat .env",
            "rg CLE .env",
            "git show HEAD:.env",
            "cat *.pem",
            "cat secrets/a.txt",
            "git log -p -- .env",
            "git blame --contents=.env -- src/main.rs",
            "git blame --ignore-revs-file=.env src/main.rs",
            "git blame -S.env src/main.rs",
            "rg -f.env x",
        ],
    );
    accepted(&p, repo, &["rg CLE", "git log -p", "git diff", "git show HEAD", "grep -A2 -rn CLE src", "ls | grep env", "cat src/main.rs"]);
}

#[test]
fn symlinks_and_working_folder() {
    let d = tempfile::tempdir().unwrap();
    let repo = d.path().join("repo");
    let dehors = d.path().join("dehors");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::create_dir_all(&dehors).unwrap();
    std::fs::write(dehors.join("secret.txt"), "x").unwrap();
    std::os::unix::fs::symlink(&dehors, repo.join("lien")).unwrap();
    let p = pol(&repo);
    refused(
        &p,
        &repo,
        &[
            "cat lien/secret.txt",
            "rg x lien",
            "git blame --contents=lien/secret.txt -- src",
            "git blame --ignore-revs-file=lien/secret.txt -- src",
            "git blame -Slien/secret.txt -- src",
        ],
    );
    assert!(matches!(p.decide("Read", &json!({"file_path": repo.join("lien").join("secret.txt")}), &repo), Decision::Deny(_)));
    assert!(matches!(p.decide("Read", &json!({"file_path": repo.join("lien").join("..").join("x")}), &repo), Decision::Deny(_)));
    assert!(matches!(p.decide("Glob", &json!({"pattern": "/etc/*"}), &repo), Decision::Deny(_)));
    assert!(matches!(p.decide("Glob", &json!({"pattern": "../*"}), &repo), Decision::Deny(_)));
    // Working folder outside the repositories: neither commands nor searches without a path.
    refused(&p, &dehors, &["rg x"]);
    assert!(matches!(p.decide("Grep", &json!({"pattern": "x"}), &dehors), Decision::Deny(_)));
}

#[test]
fn outils_integres() {
    let d = tempfile::tempdir().unwrap();
    let p = pol(d.path());
    let f = d.path().join("a.rs");
    std::fs::write(&f, "x").unwrap();
    assert_eq!(p.decide("Read", &json!({"file_path": f}), d.path()), Decision::Allow);
    assert!(matches!(p.decide("Read", &json!({"file_path": "/etc/passwd"}), d.path()), Decision::Deny(_)));
    assert!(matches!(p.decide("Write", &json!({"file_path": f}), d.path()), Decision::Deny(_)));
    assert!(matches!(p.decide("WebFetch", &json!({"url": "https://x"}), d.path()), Decision::Deny(_)));
    assert_eq!(p.decide("Grep", &json!({"pattern": "creneau"}), d.path()), Decision::Allow);
    assert_eq!(p.decide("Grep", &json!({"pattern": "a..b"}), d.path()), Decision::Allow, "regex, not a path");
    let mut none = p.clone();
    none.tools_enabled = false;
    assert!(matches!(none.decide("Read", &json!({"file_path": f}), d.path()), Decision::Deny(_)));
}

#[test]
fn crochet_et_budget() {
    let d = tempfile::tempdir().unwrap();
    let mut p = pol(d.path());
    p.max_tool_calls = 2;
    p.counter_file = Some(d.path().join("count"));
    let pf = d.path().join("policy.json");
    p.write_to(&pf).unwrap();
    let call = json!({"tool_name":"Grep","tool_input":{"pattern":"x"},"cwd":d.path()}).to_string();
    assert_eq!(hook_main(&pf, &call), 0);
    assert_eq!(hook_main(&pf, &call), 0);
    assert_eq!(hook_main(&pf, &call), 2, "budget dépassé");
    let post = json!({"tool_name":"mcp__slack__slack_send_message","tool_input":{}}).to_string();
    assert_eq!(hook_main(&pf, &post), 2);
    assert_eq!(hook_main(&pf, "pas du json"), 2);
    assert_eq!(hook_main(&d.path().join("absente.json"), &call), 2);
    assert_eq!(fail_closed(|| panic!("boum")), 2, "panic: denied");
    assert_eq!(fail_closed(|| 1), 2, "never a non-blocking code");
}

#[test]
fn budget_held_under_parallel_calls() {
    let d = tempfile::tempdir().unwrap();
    let mut p = pol(d.path());
    p.max_tool_calls = 10;
    p.counter_file = Some(d.path().join("count"));
    let allowed: usize = std::thread::scope(|s| {
        let hs: Vec<_> = (0..40).map(|_| s.spawn(|| p.count_call() == Decision::Allow)).collect();
        hs.into_iter().map(|h| usize::from(h.join().unwrap())).sum()
    });
    assert_eq!(allowed, 10);
}
