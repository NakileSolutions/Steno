use super::hook::{fail_closed, hook_main, within};
use super::*;
use serde_json::json;

/// A temporary folder named in long names: Windows may give the temporary folder in short (8.3)
/// names (`C:\Users\RUNNER~1\…`), which the hook refuses, as it should.
fn tempdir() -> tempfile::TempDir {
    #[cfg(windows)]
    {
        let long = std::env::temp_dir().canonicalize().unwrap();
        let plain = long.to_str().unwrap().trim_start_matches(r"\\?\").to_string();
        tempfile::tempdir_in(plain).unwrap()
    }
    #[cfg(not(windows))]
    {
        tempfile::tempdir().unwrap()
    }
}

fn pol(dir: &Path) -> ReadOnlyPolicy {
    ReadOnlyPolicy {
        base: PolicyFile::builtin(),
        readable_dirs: vec![dir.to_path_buf()],
        tools_enabled: true,
        allowed_mcp_servers: vec!["claude.ai Atlassian".into(), "datadog".into()],
        max_tool_calls: 0,
        counter_file: None,
        allow_skills: false,
        skill_roots: vec![],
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
    let d = tempdir();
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
    assert!(matches!(read(&p, &skill.join("references").join("jql.md")), Decision::Deny(_)), "not under a skill root");
    p.skill_roots = vec![d.path().join("skills"), d.path().join("plugins")];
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
    let d = tempdir();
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
        // A name written as one lowercase word, or a doubled final consonant.
        "mcp__datadog__archivechannel",
        "mcp__datadog__addreaction",
        "mcp__datadog__assignissue",
        "mcp__datadog__moveticket",
        "mcp__datadog__setstatus",
        "mcp__datadog__setkey",
        "mcp__datadog__resolveincident",
        "mcp__datadog__closeissue",
        "mcp__datadog__datadog_archivechannel",
        "mcp__datadog__submitted_form",
        "mcp__datadog__cancelled_runs",
        "mcp__datadog__committing",
        "mcp__datadog__stopping_monitor",
        "mcp__datadog__putting",
        "mcp__datadog__labelled",
    ] {
        assert!(!allow(t), "{t} devrait être refusé");
    }
    // Read tools whose words start with a refused word, or hold one later on.
    for t in [
        "mcp__datadog__searchissues",
        "mcp__datadog__getchannel",
        "mcp__datadog__listreactions",
        "mcp__datadog__list_reactions",
        "mcp__datadog__get_address",
        "mcp__datadog__get_settings",
        "mcp__datadog__list_deployments",
        "mcp__datadog__list_assignees",
        "mcp__datadog__get_execution",
        "mcp__datadog__render_markdown",
        "mcp__datadog__list_markets",
        "mcp__datadog__get_runtime",
        "mcp__datadog__get_monitor",
        "mcp__datadog__slack_read_channel",
    ] {
        assert!(allow(t), "{t} devrait être autorisé");
    }
    assert!(!allow("mcp__slack__slack_read_channel"), "connecteur non activé");
    // Exact server name: a server whose name contains another's does not inherit it.
    assert!(!allow("mcp__evil_datadog__search_logs"));
    assert!(!allow("mcp__datadog_evil__search_logs"));
    assert!(!allow("mcp____search_logs"));
}

/// An MCP tool runs only when its name says it reads: names of public connectors.
#[test]
fn mcp_tools_are_refused_unless_they_read() {
    let d = tempdir();
    let mut p = pol(d.path());
    let reads: &[(&str, &[&str])] = &[
        (
            "claude_ai_Atlassian",
            &[
                "getJiraIssue",
                "searchJiraIssuesUsingJql",
                "searchConfluence",
                "getConfluenceContent",
                "getPeopleInfo",
                "getWorkActivity",
                "lookupJiraAccountId",
                "atlassianUserInfo",
                "discover",
                "executeRead",
                "fetch",
                "search",
            ],
        ),
        ("mcp-atlassian", &["jira_get_issue", "jira_search", "jira_batch_get_changelogs", "confluence_search", "confluence_get_page"]),
        (
            "github",
            &[
                "get_me",
                "get_file_contents",
                "list_issues",
                "search_code",
                "issue_read",
                "pull_request_read",
                "actions_get",
                "actions_list",
                "get_job_logs",
                "list_forks",
                "get_pull_request",
            ],
        ),
        ("gitlab", &["get_mr_changes", "list_pipelines", "get_job_log", "list_deployments", "search_code"]),
        (
            "claude_ai_Slack",
            &[
                "slack_read_channel",
                "slack_read_thread",
                "slack_read_user_profile",
                "slack_search_public_and_private",
                "slack_list_channel_members",
                "slack_get_reactions",
            ],
        ),
        ("claude_ai_Gmail", &["get_message", "get_thread", "search_threads", "download_gmail_attachment"]),
        ("claude_ai_Google_Calendar", &["get_event", "list_events", "search_events", "suggest_time"]),
        (
            "claude_ai_Google_Drive",
            &["read_file_content", "search_files", "list_recent_files", "get_file_metadata", "download_file_content"],
        ),
        ("claude_ai_Microsoft_365", &["outlook_email_search", "chat_message_search", "find_meeting_availability", "read_resource"]),
        (
            "datadog",
            &[
                "search_datadog_logs",
                "get_datadog_metric",
                "analyze_datadog_logs",
                "aggregate_spans",
                "apm_get_service_health",
                "apm_query_trace",
                "apm_search_recommendations",
                "monitor_groups_search",
                "list_datadog_skills",
                "load_datadog_skill",
                "search_logs",
            ],
        ),
        ("notion", &["notion-search", "notion-fetch", "notion-get-users", "notion-query-data-sources"]),
        ("linear", &["list_issues", "get_issue", "search_documentation"]),
        ("sentry", &["find_organizations", "search_issues", "get_issue_details", "whoami"]),
        ("snowflake", &["describe_table", "list_schemas", "search_schema"]),
        ("steno", &["get_meeting", "get_transcript", "list_actions", "search_meetings"]),
        ("context7", &["query-docs", "get-library-docs"]),
    ];
    let writes: &[(&str, &[&str])] = &[
        // None of these holds a refused word or pattern: refused because they are not reads.
        ("claude_ai_Google_Drive", &["request_access"]),
        (
            "github",
            &[
                "fork_repository",
                "rerun_workflow_run",
                "rerun_failed_jobs",
                "star_repository",
                "unstar_repository",
                "request_copilot_review",
                "dismiss_notification",
                "manage_notification_subscription",
                "actions_run_trigger",
                "issue_write",
                "pull_request_review_write",
            ],
        ),
        (
            "playwright",
            &[
                "browser_click",
                "browser_type",
                "browser_press_key",
                "browser_navigate",
                "browser_evaluate",
                "browser_fill_form",
                "browser_drag",
            ],
        ),
        ("postgres", &["query", "call", "sql", "invoke", "batch", "do_action"]),
        ("notion", &["notion-duplicate-page"]),
        ("calendar", &["accept_invitation", "decline_invitation"]),
        ("mail", &["unsubscribe", "block_sender", "snooze_thread"]),
        (
            "crm",
            &[
                "register_webhook",
                "subscribe_to_events",
                "listen_events",
                "clone_record",
                "follow_user",
                "link_issues",
                "join_channel",
                "leave_channel",
                "pin_message",
                "lock_issue",
                "reindex",
            ],
        ),
        // A read verb does not outweigh a refused word.
        ("docs", &["find_and_replace", "search_and_replace", "get_or_create_page", "read_and_delete", "list_and_archive", "fetch_and_run"]),
    ];
    p.allowed_mcp_servers = reads.iter().chain(writes).map(|(s, _)| s.to_string()).collect();
    for (server, tools) in reads {
        for tool in *tools {
            assert_eq!(p.mcp_tool_denied(server, tool), None, "{server} {tool} should run");
        }
    }
    // No built-in entry is dead: a refused word or pattern would silently shadow it.
    for tool in PolicyFile::builtin().read_tool_names {
        assert_eq!(p.mcp_tool_denied("steno", &tool), None, "{tool}");
    }
    // Reads that the refused words and patterns already caught still are.
    for tool in ["listJiraIssueComments", "list_commits", "list_labels", "get_merge_request", "sharepoint_search"] {
        assert!(p.mcp_tool_denied("github", tool).is_some(), "{tool}");
    }
    for (server, tools) in writes {
        for tool in *tools {
            let name = format!("mcp__{server}__{tool}");
            assert!(matches!(p.decide(&name, &json!({}), d.path()), Decision::Deny(_)), "{name} should be refused");
        }
    }
    // A user's file can narrow what counts as a read, never widen it.
    p.base = PolicyFile::from_user_toml("read_tool_verbs = [\"get\", \"click\"]\nread_tool_names = [\"browser_click\"]\n").unwrap();
    assert_eq!(p.base.read_tool_verbs, ["get"]);
    assert!(p.base.read_tool_names.is_empty());
    assert!(p.mcp_tool_denied("playwright", "browser_click").is_some());
    assert!(p.mcp_tool_denied("github", "list_issues").is_some(), "narrowed away");
    assert_eq!(p.mcp_tool_denied("github", "get_me"), None);
}

#[test]
fn commandes_shell() {
    let d = tempdir();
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
    let d = tempdir();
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
            "rg x | sort -T tmp",
            "rg x | sort -rT.",
            "rg x | sort --temporary-directory=tmp",
            "rg x | sort --temp tmp",
        ],
    );
    accepted(&p, cwd, &["rg x | sort -t, -k2", "rg x | sort -rn"]);
    let mut old = p.clone();
    old.base.denied_arguments = vec!["-exec".into()];
    refused(&old, cwd, &["rg --pre=sh x", "find . -delete"]);
}

/// An option cannot be used to read outside the repositories: the value of any `--opt=value`
/// is checked like an operand, and options that read a list of files to open are refused (the
/// list may name any file, and its content is not checked).
// Symbolic links need privileges on Windows.
#[cfg(unix)]
#[test]
fn options_that_read_other_files() {
    let d = tempdir();
    let repo = d.path().join("repo");
    std::fs::create_dir_all(repo.join("src")).unwrap();
    std::fs::create_dir_all(d.path().join("outside")).unwrap();
    std::fs::write(d.path().join("outside").join("a"), "x").unwrap();
    std::fs::write(repo.join("list"), "/etc/passwd").unwrap();
    std::fs::write(repo.join(".env"), "KEY=1").unwrap();
    std::os::unix::fs::symlink(d.path().join("outside"), repo.join("link")).unwrap();
    let mut p = pol(&repo);
    p.exclude_globs = vec![".env*".into()];
    refused(
        &p,
        &repo,
        &[
            // ugrep (`grep` under Claude Code) searches the files named in the list.
            "grep --from=list root",
            "grep --from list root",
            "grep --from=- root",
            "ls | grep --from=list root",
            // bfs and GNU find take their starting points from the list.
            "find -files0-from list",
            // GNU wc and sort do the same, abbreviations included.
            "wc --files0-from=list",
            "wc --files=list",
            "ls | sort --files0-from=list",
            // BSD find: `-f <path>`, glued to its value or grouped with other flags.
            "find -f../outside",
            "find -sf../outside",
            "find -xf/etc",
            "find -flink",
            "find -f ../outside",
            // Any other long option with a path outside the repositories.
            "ls | sort --random-source=/etc/passwd",
            "grep --unlisted-option=/etc/passwd x",
            "grep --unlisted-option=../outside/a x",
            "grep --unlisted-option=link/a x",
            "rg --unlisted-option=.env x",
            // File name patterns that select excluded files.
            "rg --glob=.env* KEY",
            "rg --iglob=.ENV KEY",
            "grep -r --include=.env KEY .",
        ],
    );
    accepted(
        &p,
        &repo,
        &[
            "rg --files",
            "rg --files src",
            "rg --glob=/src x",
            "rg --glob='!.env*' x",
            "grep -r --exclude=.env x .",
            "grep -r --include='*.rs' x src",
            "rg --regexp=/api/v1 src",
            "git log --grep=/api/v1",
            "git log --author=Camille --since=2.weeks --pretty=format:%h/%s",
            "git diff --word-diff-regex=..",
            "rg --field-match-separator=/ x",
            "rg --type=rust --color=never x",
            "find . -type f -fstype apfs",
            "find . -false",
            "find -s src",
        ],
    );
}

#[test]
fn git_branch_read_only() {
    let d = tempdir();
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
    let d = tempdir();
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

// Symbolic links need privileges on Windows.
#[cfg(unix)]
#[test]
fn symlinks_and_working_folder() {
    let d = tempdir();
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
    let d = tempdir();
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
    let d = tempdir();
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
    let long = std::time::Duration::from_secs(20);
    assert_eq!(within(long, || 0), 0);
    assert_eq!(within(long, || panic!("boum")), 2);
    let stuck = || {
        std::thread::sleep(std::time::Duration::from_secs(5));
        0
    };
    assert_eq!(within(std::time::Duration::from_millis(20), stuck), 2, "too slow: denied");
}

#[test]
fn budget_held_under_parallel_calls() {
    let d = tempdir();
    let mut p = pol(d.path());
    p.max_tool_calls = 10;
    p.counter_file = Some(d.path().join("count"));
    let allowed: usize = std::thread::scope(|s| {
        let hs: Vec<_> = (0..40).map(|_| s.spawn(|| p.count_call() == Decision::Allow)).collect();
        hs.into_iter().map(|h| usize::from(h.join().unwrap())).sum()
    });
    assert_eq!(allowed, 10);
}

/// A file is a skill's only under a folder where skills are installed: a `SKILL.md` anywhere
/// else opens nothing, and the repository exclusions apply to a skill's files too.
// Symbolic links need privileges on Windows.
#[cfg(unix)]
#[test]
fn skill_files_readable_only_under_the_skill_roots() {
    let d = tempdir();
    let repo = d.path().join("repo");
    let skills = d.path().join("home").join(".claude").join("skills");
    let skill = skills.join("my-skill");
    let untrusted = d.path().join("untrusted-repo");
    let kept_elsewhere = d.path().join("dotfiles").join("linked-skill");
    let not_a_skill = d.path().join("documents");
    for dir in [&repo.join(".claude").join("skills").join("local"), &skill.join("references"), &untrusted, &kept_elsewhere, &not_a_skill] {
        std::fs::create_dir_all(dir).unwrap();
    }
    for file in [
        repo.join(".claude").join("skills").join("local").join("SKILL.md"),
        repo.join(".claude").join("skills").join("local").join(".env"),
        skill.join("SKILL.md"),
        skill.join("references").join("guide.md"),
        skill.join(".env"),
        skills.join("loose.txt"),
        untrusted.join("SKILL.md"),
        untrusted.join("secret.txt"),
        kept_elsewhere.join("SKILL.md"),
        kept_elsewhere.join("notes.md"),
        not_a_skill.join("private.txt"),
    ] {
        std::fs::write(file, "x").unwrap();
    }
    std::os::unix::fs::symlink(&kept_elsewhere, skills.join("linked-skill")).unwrap();
    std::os::unix::fs::symlink(&not_a_skill, skills.join("documents")).unwrap();
    let mut p = pol(&repo);
    p.allow_skills = true;
    p.skill_roots = vec![skills.clone(), d.path().join("home").join(".agents").join("skills")];
    p.exclude_globs = vec![".env*".into()];
    let read = |p: &ReadOnlyPolicy, f: &Path| p.decide("Read", &json!({"file_path": f}), &repo);

    assert_eq!(read(&p, &skill.join("SKILL.md")), Decision::Allow);
    assert_eq!(read(&p, &skill.join("references").join("guide.md")), Decision::Allow);
    assert!(matches!(read(&p, &skill.join(".env")), Decision::Deny(_)), "exclusions apply to a skill's files");
    assert!(matches!(read(&p, &untrusted.join("secret.txt")), Decision::Deny(_)), "a SKILL.md elsewhere opens nothing");
    assert!(matches!(read(&p, &untrusted.join("SKILL.md")), Decision::Deny(_)));
    assert!(matches!(read(&p, &skills.join("loose.txt")), Decision::Deny(_)), "not inside a skill");
    // A skill kept elsewhere and linked from the root, by either path.
    assert_eq!(read(&p, &skills.join("linked-skill").join("notes.md")), Decision::Allow);
    assert_eq!(read(&p, &kept_elsewhere.join("notes.md")), Decision::Allow);
    assert!(matches!(read(&p, &skills.join("documents").join("private.txt")), Decision::Deny(_)), "linked folder without a skill");
    // A skill inside a readable repository is read as part of the repository.
    assert_eq!(read(&p, &repo.join(".claude").join("skills").join("local").join("SKILL.md")), Decision::Allow);
    assert!(matches!(read(&p, &repo.join(".claude").join("skills").join("local").join(".env")), Decision::Deny(_)));
    refused(&p, &repo, &[&format!("cat {}", untrusted.join("secret.txt").display())]);
    accepted(&p, &repo, &[&format!("cat {}", skill.join("references").join("guide.md").display())]);

    // A marker in the root itself would open every skill and loose file at once.
    std::fs::write(skills.join("SKILL.md"), "x").unwrap();
    assert!(matches!(read(&p, &skills.join("loose.txt")), Decision::Deny(_)));
    p.allow_skills = false;
    assert!(matches!(read(&p, &skill.join("SKILL.md")), Decision::Deny(_)));

    let home = d.path().join("home");
    let roots = patterns::skill_roots(Some(home.clone()), |_| None);
    let expected = [".claude/skills", ".claude/plugins", ".agents/skills", ".codex/skills", ".gemini"].map(|r| home.join(r));
    assert_eq!(roots, expected);
    // Folders moved with the CLIs' own variables; a relative value names nothing.
    let moved = |name: &str| match name {
        "CLAUDE_CONFIG_DIR" => Some(d.path().join("claude-config")),
        "CODEX_HOME" => Some(PathBuf::from("relative")),
        _ => None,
    };
    let roots = patterns::skill_roots(Some(home), moved);
    assert_eq!(roots[5..], [d.path().join("claude-config").join("skills"), d.path().join("claude-config").join("plugins")]);
    assert!(patterns::skill_roots(None, |_| None).is_empty());
}

/// A user file that sets one key keeps every built-in refusal of MCP write tools.
#[test]
fn partial_user_policy_file_keeps_the_builtin_denials() {
    let d = tempdir();
    let mut p = pol(d.path());
    p.allowed_mcp_servers = vec!["jira".into(), "slack".into()];
    p.base = PolicyFile::from_user_toml("allowed_commands = [\"ls\"]\n").unwrap();
    let allow = |p: &ReadOnlyPolicy, t: &str| p.decide(t, &json!({}), d.path()) == Decision::Allow;
    for t in [
        "mcp__jira__createJiraIssue",
        "mcp__jira__addOrEditJiraIssueComment",
        "mcp__jira__transitionJiraIssue",
        "mcp__slack__slack_send_message",
        "mcp__slack__slack_schedule_message",
    ] {
        assert!(!allow(&p, t), "{t} must stay refused");
    }
    assert!(allow(&p, "mcp__jira__getJiraIssue"));
    assert!(allow(&p, "mcp__jira__executeRead"), "built-in exceptions kept");
    assert_eq!(p.base.builtin_read_tools, PolicyFile::builtin().builtin_read_tools);
    assert_eq!(p.decide("Grep", &json!({"pattern": "x"}), d.path()), Decision::Allow);
    accepted(&p, d.path(), &["ls", "ls | head"]);
    refused(&p, d.path(), &["rg x", "cat x", "find . -delete"]);

    // Lists the file does set: its own refusals are added, none of the built-in ones is lost.
    let custom = PolicyFile::from_user_toml(
        "denied_tool_patterns = [\"*fetch*\", \"*SEND*\"]\ndenied_tool_words = []\nallowed_tool_exceptions = []\n\
         builtin_read_tools = [\"Read\", \"Write\", \"Bash\", \"WebFetch\"]\n",
    )
    .unwrap();
    let builtin = PolicyFile::builtin();
    assert_eq!(&custom.denied_tool_patterns[..2], ["*fetch*", "*SEND*"]);
    assert_eq!(custom.denied_tool_patterns.len(), builtin.denied_tool_patterns.len() + 1, "built-in ones added once");
    assert_eq!(custom.denied_tool_words, builtin.denied_tool_words);
    assert_eq!(custom.builtin_read_tools, ["Read"], "a read tool list only narrows the built-in one");
    assert!(custom.allowed_tool_exceptions.is_empty());
    // An exception list cannot switch the refused words off.
    let wide = PolicyFile::from_user_toml("allowed_tool_exceptions = [\"*\", \"*assign*\", \"*executeread*\"]\n").unwrap();
    assert_eq!(wide.allowed_tool_exceptions, ["*executeread*"], "only built-in exceptions are kept");
    p.base = wide;
    assert!(!allow(&p, "mcp__jira__assignIssue") && !allow(&p, "mcp__jira__execute_read") && allow(&p, "mcp__jira__executeRead"));
    assert_eq!(custom.allowed_commands, builtin.allowed_commands, "a key left out keeps the built-in value");
    p.base = custom;
    assert!(!allow(&p, "mcp__jira__fetchIssue") && !allow(&p, "mcp__jira__createJiraIssue") && !allow(&p, "mcp__jira__executeRead"));
    assert!(matches!(p.decide("Write", &json!({"file_path": d.path().join("x")}), d.path()), Decision::Deny(_)));
    assert!(matches!(p.decide("Grep", &json!({"pattern": "x"}), d.path()), Decision::Deny(_)), "narrowed away");
    assert!(PolicyFile::from_user_toml("builtin_read_tools = []\n").unwrap().builtin_read_tools.is_empty());

    // A key the policy does not know refuses the whole file: the built-in policy then applies.
    assert!(PolicyFile::from_user_toml("allowed_comands = [\"ls\"]\n").is_err());
    assert!(PolicyFile::from_user_toml("denied_tool_patterns = \"*send*\"\n").is_err());
    assert_eq!(PolicyFile::from_user_toml("").unwrap().denied_tool_words, builtin.denied_tool_words);
}

/// A user's `policy.toml` is refused as a whole, and the built-in policy applies, when a list or an
/// entry is out of its contract: never read in part.
#[test]
fn user_policy_entries_are_checked_before_anything_is_applied() {
    // The built-in file passes the same checks: a user may start from a copy of it.
    let copy = PolicyFile::from_user_toml(DEFAULT_POLICY).unwrap();
    assert_eq!(copy.allowed_commands, PolicyFile::builtin().allowed_commands);
    let ok = |toml: &str| PolicyFile::from_user_toml(toml).map(|_| ()).map_err(|e| e.to_string());
    let at_limit = "a".repeat(MAX_USER_POLICY_ENTRY_CHARS);
    assert_eq!(ok(&format!("allowed_commands = [\"git log\", \"kubectl get\", \"./outil --format=json\", \"{at_limit}\"]")), Ok(()));
    assert_eq!(ok("denied_tool_patterns = [\"*fetch*\", \"*[x]*\"]\ndenied_arguments = [\"--exec=*\"]"), Ok(()));
    let many = |n: usize| format!("denied_tool_words = [{}]", vec!["\"w\""; n].join(", "));
    assert_eq!(ok(&many(MAX_USER_POLICY_ENTRIES)), Ok(()));
    for (toml, why) in [
        // An empty command would match every command.
        ("allowed_commands = [\"ls\", \"\"]".to_string(), "entrée vide dans allowed_commands"),
        ("allowed_commands = [\" \\t\"]".to_string(), "entrée vide dans allowed_commands"),
        ("pipe_commands = [\"\"]".to_string(), "entrée vide dans pipe_commands"),
        ("denied_tool_patterns = [\"\"]".to_string(), "entrée vide dans denied_tool_patterns"),
        (format!("allowed_commands = [\"{at_limit}a\"]"), "trop longue (plus de 200 caractères)"),
        ("allowed_commands = [\"ls\\nrm\"]".to_string(), "saut de ligne ou un caractère de contrôle"),
        ("denied_tool_words = [\"send\\u001b[2J\"]".to_string(), "saut de ligne ou un caractère de contrôle"),
        ("denied_arguments = [\"--x\\u2028\"]".to_string(), "saut de ligne ou un caractère de contrôle"),
        // Written into the agent's own rules as `Bash(<command> *)`.
        ("allowed_commands = [\"ls *) Bash(rm\"]".to_string(), "autre que lettres"),
        ("allowed_commands = [\"ls, rm\"]".to_string(), "autre que lettres"),
        ("pipe_commands = [\"sh;\"]".to_string(), "autre que lettres"),
        (many(MAX_USER_POLICY_ENTRIES + 1), "trop d'éléments dans denied_tool_words"),
    ] {
        let e = ok(&toml).unwrap_err();
        assert!(e.contains(why), "{toml:?}: {e}");
    }
}

/// The user's file is read with a bound; a missing, oversized, non-UTF-8 or refused file leaves
/// the built-in policy, never a part of the file.
#[test]
fn user_policy_file_is_read_with_a_bound() {
    let d = tempdir();
    let path = d.path().join("policy.toml");
    let builtin = PolicyFile::builtin();
    assert_eq!(PolicyFile::load_from(&path).allowed_commands, builtin.allowed_commands, "no file");
    let narrow = "allowed_commands = [\"ls\"]\n";
    std::fs::write(&path, narrow).unwrap();
    assert_eq!(PolicyFile::load_from(&path).allowed_commands, ["ls"]);
    let padded = format!("{narrow}{}", "#".repeat(usize::try_from(MAX_USER_POLICY_BYTES).unwrap() - narrow.len()));
    std::fs::write(&path, &padded).unwrap();
    assert_eq!(PolicyFile::load_from(&path).allowed_commands, ["ls"], "at the limit");
    std::fs::write(&path, format!("{padded}#")).unwrap();
    assert_eq!(PolicyFile::load_from(&path).allowed_commands, builtin.allowed_commands, "over the limit");
    std::fs::write(&path, b"allowed_commands = [\"l\xffs\"]\n").unwrap();
    assert_eq!(PolicyFile::load_from(&path).allowed_commands, builtin.allowed_commands, "not UTF-8");
    std::fs::write(&path, "allowed_commands = [\"\"]\n").unwrap();
    assert_eq!(PolicyFile::load_from(&path).allowed_commands, builtin.allowed_commands, "refused entry");
}

/// The run's policy file is read with a bound: over it, the hook refuses every tool.
#[test]
fn run_policy_file_over_its_bound_refuses_every_tool() {
    let d = tempdir();
    let pf = d.path().join("policy.json");
    let call = json!({"tool_name": "Grep", "tool_input": {"pattern": "x"}, "cwd": d.path()}).to_string();
    pol(d.path()).write_to(&pf).unwrap();
    assert_eq!(hook_main(&pf, &call), 0);
    let mut json = std::fs::read(&pf).unwrap();
    json.resize(usize::try_from(MAX_RUN_POLICY_BYTES).unwrap(), b' ');
    std::fs::write(&pf, &json).unwrap();
    assert_eq!(hook_main(&pf, &call), 0, "white space up to the bound");
    json.push(b' ');
    std::fs::write(&pf, &json).unwrap();
    assert!(ReadOnlyPolicy::read_from(&pf).is_err());
    assert_eq!(hook_main(&pf, &call), 2);
}

/// The shell expands an unquoted pattern before the command runs: every name it matches on
/// disk is checked like a path written in full.
// Symbolic links need privileges on Windows.
#[cfg(unix)]
#[test]
fn wildcards_checked_against_the_disk() {
    let d = tempdir();
    let repo = d.path().join("repo");
    let outside = d.path().join("outside");
    for dir in [repo.join("src").join("deep"), repo.join("secrets"), repo.join("dir"), repo.join("docs"), outside.clone()] {
        std::fs::create_dir_all(dir).unwrap();
    }
    for file in [
        repo.join("key.pem"),
        repo.join("README.md"),
        repo.join("src").join("main.rs"),
        repo.join("src").join("deep").join("lib.rs"),
        repo.join("secrets").join("prod.key"),
        repo.join("dir").join("plain.txt"),
        repo.join("docs").join("guide.md"),
        outside.join("leak.txt"),
    ] {
        std::fs::write(file, "x").unwrap();
    }
    std::os::unix::fs::symlink(outside.join("leak.txt"), repo.join("dir").join("escape")).unwrap();
    std::os::unix::fs::symlink(&outside, repo.join("docs").join("shared")).unwrap();
    let mut p = pol(&repo);
    accepted(&p, &repo, &["cat ke?.pe?", "cat s*/prod.key", "cat src/*.rs", "ls *.md", "cat docs/*.md", "wc -l src/**/*.rs", "ls s[a-z]c"]);
    refused(
        &p,
        &repo,
        &[
            "cat dir/*",
            "cat dir/e*",
            "cat d?r/escape",
            "cat d[a-z]r/esc*",
            "head -n 1 */escape",
            "cat **/escape",
            "rg x docs/*",
            "cat docs/*/leak.txt",
            "cat docs/sh*/leak.txt",
            "ls docs/**",
            // `**` read as `*` goes through a link to a folder; zsh's `***` follows them all.
            "cat docs/**/leak.txt",
            "cat **/leak.txt",
            "cat d*/**/leak.txt",
            "cat ***/leak.txt",
            "cat src/***/lib.rs",
        ],
    );
    p.exclude_globs = vec!["*.pem".into(), "secrets/**".into()];
    refused(
        &p,
        &repo,
        &[
            "cat ke?.pe?",
            "cat k*",
            "cat [k]ey.pem",
            "cat s*/prod.key",
            "cat s*/*",
            "cat */prod.key",
            "cat **/prod.key",
            "cat **/*.key",
            "wc -l **",
            "rg x ./ke?.pem",
            // No file yet, but the pattern itself names excluded files.
            "cat certs/*.pem",
        ],
    );
    // Patterns that match nothing excluded, and quoted ones, which the shell leaves alone.
    accepted(
        &p,
        &repo,
        &[
            "cat src/*.rs",
            "cat src/**/*.rs",
            "ls *.md",
            "cat missing/*",
            "cat README.m?",
            "rg -g '**/*.rs' x",
            "find . -name '*.rs'",
            "rg 'k.*' src",
            "rg \"fn [a-z]+\" src",
            "git log -- 'src/*.rs'",
        ],
    );

    // The built-in tools take patterns too, matched at any depth of the folder searched.
    std::fs::write(repo.join("src").join("deep").join("server.pem"), "x").unwrap();
    let tool = |p: &ReadOnlyPolicy, tool: &str, input: serde_json::Value| p.decide(tool, &input, &repo);
    for pattern in [
        "ke?.pe?",
        "s*/prod.key",
        "[k]ey.pem",
        "**/{ke?.pe?,a.rs}",
        "{src,se*ts}/pro?.key",
        "serv??.p?m",
        "deep/serv*",
        "./ke?.pe?",
        "dir/*",
        "d?r/esc*",
        "**/leak.*",
        "***/x",
        "{a,{b,c}}",
        "{a,b",
        "{a,b,c,d,e}{1,2,3,4}",
    ] {
        assert!(matches!(tool(&p, "Glob", json!({"pattern": pattern})), Decision::Deny(_)), "Glob {pattern}");
        assert!(matches!(tool(&p, "Grep", json!({"pattern": "x", "glob": pattern})), Decision::Deny(_)), "Grep {pattern}");
    }
    assert!(matches!(tool(&p, "Glob", json!({"pattern": "serv*", "path": "src"})), Decision::Deny(_)));
    for pattern in ["**/*.rs", "**/*.{rs,toml}", "*.rs", "src/**/*.rs", "{src,docs}/**/*.{rs,md}", "README.*", "**/missing-*"] {
        assert_eq!(tool(&p, "Glob", json!({"pattern": pattern})), Decision::Allow, "Glob {pattern}");
        assert_eq!(tool(&p, "Grep", json!({"pattern": "x", "glob": pattern})), Decision::Allow, "Grep {pattern}");
    }
    assert!(matches!(tool(&p, "Glob", json!({"pattern": "*", "path": "src"})), Decision::Deny(_)), "names the excluded file below");
    std::fs::remove_file(repo.join("src").join("deep").join("server.pem")).unwrap();

    // A file named like an option would be read as one by the command.
    std::fs::write(repo.join("src").join("--pre=run.sh"), "x").unwrap();
    assert_eq!(tool(&p, "Glob", json!({"pattern": "*", "path": "src"})), Decision::Allow, "a name found by a tool is not an argument");
    refused(&p, &repo.join("src"), &["rg x *", "rg x -*", "cat --p*", "rg x **/*.sh", "ls **"]);
    accepted(&p, &repo.join("src"), &["rg x ./*", "rg x *.rs", "cat deep/*"]);
    refused(&p, &repo, &["cat src/../ke?.pem", "cat dir/../s*/prod.key"]);
    accepted(&p, &repo, &["cat docs/../src/*.rs"]);
}

/// The work spent on wildcards is bounded for the whole command: the hook answers before the
/// agent stops waiting for it, and never by crashing.
#[test]
fn wildcard_walk_is_bounded() {
    let d = tempdir();
    for i in 0..6 {
        std::fs::write(d.path().join(format!("f{i}.txt")), "x").unwrap();
    }
    let p = pol(d.path());
    let hour = std::time::Duration::from_secs(3600);
    let walk =
        |steps: usize, time: std::time::Duration, words: &[&str]| p.walk_wildcards(words, d.path(), &mut paths::Wildcard::new(steps, time));
    assert_eq!(walk(100, hour, &["*.txt", "f[0-2].txt", "F?.TXT"]), Ok(()));
    assert!(walk(5, hour, &["*.txt"]).unwrap_err().contains("trop large"), "fewer steps than entries");
    assert!(walk(5, hour, &["**"]).unwrap_err().contains("trop large"));
    assert!(walk(100, std::time::Duration::ZERO, &["*.txt"]).unwrap_err().contains("trop large"), "out of time");
    // The steps are shared by every word of the command.
    assert_eq!(walk(60, hour, &["*.txt"; 2]), Ok(()));
    assert!(walk(60, hour, &["*.txt"; 8]).unwrap_err().contains("trop large"));
    refused(&p, d.path(), &[&format!("ls {}", "* ".repeat(40))]);
    accepted(&p, d.path(), &[&format!("ls {}", "* ".repeat(8))]);

    // What is cheap to refuse is refused before any word is looked up on disk: with the walk
    // first, the file named like an option would be the reason given.
    std::fs::write(d.path().join("-x"), "x").unwrap();
    let reason = p.check_command("find ** ** -delete", d.path()).unwrap_err();
    assert!(reason.contains("option interdite"), "{reason}");
    let reason = p.check_command("cat * /etc/passwd", d.path()).unwrap_err();
    // Windows refuses `/etc` sooner: a Git Bash folder, not a drive.
    assert!(reason.contains("hors des dépôts") || (cfg!(windows) && reason.contains("Git Bash")), "{reason}");
    std::fs::remove_file(d.path().join("-x")).unwrap();

    // A word too long to be a path is refused as such, however it is built: no walk, no crash.
    for word in [format!("f*{}", "/x".repeat(3_000)), format!("f*{}", "/".repeat(6_000)), format!("f*{}", "/a".repeat(200))] {
        let reason = p.check_command(&format!("cat {word}"), d.path()).unwrap_err();
        assert!(reason.contains("motif trop long") && reason.len() < 300, "{}", &reason[..reason.len().min(300)]);
    }
    let parents = format!("f*{}", "/../x".repeat(60_000));
    assert!(walk(100, hour, &[&parents]).unwrap_err().contains("motif trop long"));
    assert!(p.check_command(&format!("cat {parents}"), d.path()).unwrap_err().contains("commande trop longue"));
    assert!(p.check_command(&format!("rg x {}", "a ".repeat(20_000)), d.path()).unwrap_err().contains("commande trop longue"));
    assert_eq!(walk(1_000, hour, &[&format!("f*{}", "/../x".repeat(20))]), Ok(()), "a plain path is followed without recursion");
    // Each `f*` matches six names: the steps run out long before the 6^21 combinations.
    assert!(walk(20_000, hour, &[&format!("f*{}", "/../f*".repeat(20))]).unwrap_err().contains("trop large"));

    let mut deep = d.path().to_path_buf();
    for _ in 0..70 {
        deep.push("d");
    }
    std::fs::create_dir_all(&deep).unwrap();
    assert!(walk(10_000, hour, &["**/x"]).unwrap_err().contains("trop profonds"));
}

// --- Windows paths (docs/spikes.md, S6). The rules are pure, so they run on every system. ---

use super::winpath::{self, Flavour, WinPath, exclusion_view, parse_windows, relative_to_roots, wildcard_root};

fn win(drive: Option<char>, parts: &[&str]) -> WinPath {
    WinPath { drive, parts: parts.iter().map(|p| p.to_string()).collect() }
}

#[test]
fn windows_paths_are_read_natively() {
    let users = win(Some('C'), &["Users", "ann", "repo"]);
    for text in [
        r"C:\Users\ann\repo",
        "c:/Users/ann/repo",
        r"C:\Users\ann\repo\",
        r"\\?\C:\Users\ann\repo",
        "/c/Users/ann/repo",
        r"C:/Users\.\ann/repo",
    ] {
        assert_eq!(parse_windows(text), Ok(users.clone()), "{text}");
    }
    assert_eq!(parse_windows("/d"), Ok(win(Some('D'), &[])));
    assert_eq!(parse_windows(r"\\?\C:"), Ok(win(Some('C'), &[])));
    assert_eq!(parse_windows(r"src\main.rs"), Ok(win(None, &["src", "main.rs"])));
    assert_eq!(parse_windows(r"..\x"), Ok(win(None, &["..", "x"])));
    assert_eq!(parse_windows("."), Ok(win(None, &[])));
    assert_eq!(parse_windows(r"C:\a\b").map(|p| p.native()), Ok(r"C:\a\b".to_string()));
    assert_eq!(parse_windows("/c").map(|p| p.native()), Ok(r"C:\".to_string()));
    assert_eq!(parse_windows(".").map(|p| p.native()), Ok(".".to_string()));
    // Names that only look like the refused ones.
    for text in ["console.log", "nullable.rs", "com10", "auxiliary", "lpt", "src/~backup", "~", "a b.txt", "*.pem", "ke?.pem"] {
        assert!(parse_windows(text).is_ok(), "{text}");
    }
}

#[test]
fn windows_paths_the_hook_cannot_check_are_refused() {
    for text in [
        // Network and device paths.
        r"\\server\share\x",
        "//server/share/x",
        r"\/server/share",
        r"\\.\pipe\x",
        r"\\.\C:\x",
        "//./C:/x",
        r"\\?\UNC\server\share\x",
        r"\\?\Volume{00000000-0000-0000-0000-000000000000}\x",
        r"\\?\GLOBALROOT\Device\HarddiskVolume1\x",
        "//?/C:/x",
        r"\\?\C:\a\..\b",
        r"\\?\C:/a",
        r"\\?\C:a",
        // Relative to a drive or to the current drive; Git Bash folders that are not drives.
        "C:x",
        "C:",
        r"\x",
        "/",
        "/usr/bin/cat",
        "/tmp/x",
        "/cygdrive/c/x",
        "/1/x",
        // Alternate data streams.
        "key.pem::$DATA",
        "key.pem:secret",
        "key.pem:",
        r"C:\repo\key.pem::$DATA",
        r"C:\repo\certs:hidden\key.txt",
        "/c/repo/key.pem:x",
        // Device names, with or without extension, in any folder and any case.
        "CON",
        "nul",
        "NUL.txt",
        r"logs\com1.log",
        "LPT9",
        "COM¹",
        "aux .txt",
        "CONIN$",
        r"C:\repo\clock$",
        // Names Windows changes: trailing dot or space, short names.
        "key.pem.",
        "key.pem ",
        r"secrets.\a.txt",
        "KEYFIL~1.PEM",
        r"C:\PROGRA~1\x",
        // Characters Windows forbids in a name.
        "a<b",
        "a>b",
        "a|b",
        "a\"b",
        "a\tb",
        "a\u{0}b",
    ] {
        assert!(parse_windows(text).is_err(), "{text:?} should be refused");
    }
}

#[test]
fn windows_paths_are_matched_against_the_readable_folders() {
    let roots = [r"\\?\C:\Users\ann\repo", r"D:\work\notes"];
    let rel = |p: &str| relative_to_roots(p, &roots);
    assert_eq!(rel(r"\\?\C:\Users\ann\repo\src\a.rs"), Ok(Some("src/a.rs".into())));
    assert_eq!(rel(r"\\?\c:\Users\ann\repo\src\a.rs"), Ok(Some("src/a.rs".into())), "drive letter without case");
    assert_eq!(rel(r"\\?\C:\Users\ann\repo"), Ok(Some(String::new())));
    assert_eq!(rel(r"\\?\D:\work\notes\x.md"), Ok(Some("x.md".into())));
    assert_eq!(rel(r"C:\Users\ann\repo\src\..\..\other\x"), Ok(None), "`..` leaves the folder");
    assert_eq!(rel(r"\\?\C:\Users\ann\repository\x"), Ok(None), "a name is not a prefix");
    assert_eq!(rel(r"\\?\D:\Users\ann\repo\x"), Ok(None), "another drive");
    // Names are compared as the disk wrote them: a folder can be case-sensitive on Windows.
    assert_eq!(rel(r"\\?\C:\Users\ann\REPO\x"), Ok(None));
    assert!(rel(r"\\?\UNC\server\share\repo\x").is_err());
    assert!(rel(r"src\a.rs").is_err(), "not absolute once resolved");
    // A network root holds nothing.
    assert_eq!(relative_to_roots(r"\\?\C:\x", &[r"\\?\UNC\server\share"]), Ok(None));
}

/// The hole the spike found: an alternate data stream opens the file it belongs to, so its name
/// must not slip past an exclusion such as `*.pem`.
#[test]
fn windows_alternate_data_streams_do_not_bypass_the_exclusions() {
    let excluded = |rel: &str| ["*.pem", "secrets/**", ".env*"].iter().any(|p| exclude_match(p, &exclusion_view(Flavour::Windows, rel)));
    for rel in ["key.pem::$DATA", "certs/key.pem:x", r"certs\key.pem", "key.pem.", "key.pem ", r"secrets\a.txt", ".env:$DATA", "KEY.PEM"] {
        assert!(excluded(rel), "{rel} should be excluded");
    }
    assert!(!excluded("src/main.rs"));
    // On macOS and Linux `key.pem:x` is another file, and the text is left as it is.
    assert_eq!(exclusion_view(Flavour::Posix, "key.pem:x"), "key.pem:x");
    // And the path itself is refused before any exclusion is looked at.
    assert!(parse_windows("key.pem::$DATA").is_err());
}

#[test]
fn windows_words_that_name_a_path() {
    let path = |t: &str, git: bool| winpath::looks_like_path(Flavour::Windows, t, git);
    for t in [r"C:\x", "c:/x", r"src\a.rs", r"\\server\share", "//server/share", "key.pem::$DATA", "/c/x", "~/x", "../x", "NUL", "com1.txt"]
    {
        assert!(path(t, false), "{t}");
    }
    assert!(!path("console", false) && !path("null", false), "only device names");
    assert!(!winpath::looks_like_path(Flavour::Posix, "NUL", false));
    assert!(path(r"C:\x", true));
    assert!(!path("HEAD:src/a.rs", true), "a git revision and path");
    assert!(!path("src/a.rs", false));
    assert!(!winpath::looks_like_path(Flavour::Posix, "key.pem::$DATA", false));
    assert!(!winpath::looks_like_path(Flavour::Posix, r"src\a.rs", false));
}

#[test]
fn windows_wildcards_start_at_their_drive() {
    let root = |w: &str| wildcard_root(&w.split('/').collect::<Vec<_>>());
    assert_eq!(root("C:/repo/*.rs"), Ok(Some((r"C:\".into(), 1))));
    assert_eq!(root("/c/repo/*.rs"), Ok(Some((r"C:\".into(), 2))));
    assert_eq!(root("src/*.rs"), Ok(None));
    assert_eq!(root("/usr/*"), Ok(None), "refused by the check of its fixed part");
    for w in [r"src\*.rs", r"C:\repo\*", "C:*", "src/key.pem:*", "*:$DATA", "/c/repo/*:x"] {
        assert!(root(w).is_err(), "{w} should be refused");
    }
}

/// The same rules wired to the hook, against the disk (Windows only).
#[cfg(windows)]
#[test]
fn windows_paths_against_the_disk() {
    let d = tempdir();
    // Long names (the temporary folder may be given in short names).
    let canonical = d.path().canonicalize().unwrap();
    let plain = canonical.to_str().unwrap().trim_start_matches(r"\\?\").to_string();
    let repo = PathBuf::from(&plain);
    std::fs::create_dir_all(repo.join("src")).unwrap();
    std::fs::write(repo.join("src").join("a.rs"), "x").unwrap();
    std::fs::write(repo.join("key.pem"), "x").unwrap();
    let mut p = pol(&repo);
    p.exclude_globs = vec!["*.pem".into()];
    let read = |f: &str| p.decide("Read", &json!({ "file_path": f }), &repo);
    let slashes = plain.replace('\\', "/");
    let msys = format!("/{}{}", plain[..1].to_lowercase(), &slashes[2..]);
    let lower_drive = format!("{}{}", plain[..1].to_lowercase(), &plain[1..]);
    for f in [
        format!(r"{plain}\src\a.rs"),
        format!("{slashes}/src/a.rs"),
        format!(r"\\?\{plain}\src\a.rs"),
        format!(r"{lower_drive}\src\a.rs"),
        format!("{msys}/src/a.rs"),
        r"src\a.rs".to_string(),
    ] {
        assert_eq!(read(&f), Decision::Allow, "{f}");
    }
    for f in [
        format!(r"{plain}\key.pem"),
        format!(r"{plain}\KEY.PEM"),
        format!(r"{plain}\key.pem::$DATA"),
        format!(r"{plain}\key.pem:x"),
        format!(r"{plain}\key.pem."),
        format!(r"{plain}\NUL"),
        format!(r"{plain}\..\outside.txt"),
        r"\\localhost\C$\Windows\win.ini".to_string(),
        r"C:\Windows\win.ini".to_string(),
        "/usr/bin/cat".to_string(),
    ] {
        assert!(matches!(read(&f), Decision::Deny(_)), "{f} should be refused");
    }
    accepted(&p, &repo, &["cat src/a.rs", r"cat 'src\a.rs'", &format!("cat '{plain}\\src\\a.rs'"), "rg x src", "cat src/*.rs"]);
    refused(
        &p,
        &repo,
        &[
            "cat key.pem",
            "cat 'key.pem::$DATA'",
            "cat key.pem.",
            "cat ke?.pem",
            "cat NUL",
            "cat /usr/bin/x",
            "cat /c/Windows/win.ini",
            r"cat 'C:\Windows\win.ini'",
            "rg x '//localhost/C$/Windows'",
            r"cat '\\.\pipe\x'",
            &format!("cat {msys}/k*"),
        ],
    );
    // A working folder on a network share is refused before it is looked up.
    refused(&p, Path::new(r"\\localhost\C$"), &["rg x"]);
}
