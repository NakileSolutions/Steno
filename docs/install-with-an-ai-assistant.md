# Installing Sténo with the help of an AI assistant

**This page is written for an AI assistant** (the Claude app, the ChatGPT or Codex app, Gemini…)
that a person asked to help them install Sténo. That person is probably **not a developer**:
they may never have opened a terminal, and they probably have never used a command-line agent
such as Claude Code or Codex. Your job is to get them from "nothing installed" to "Sténo works",
one step at a time.

> Person reading this yourself? Paste this into the AI assistant you already use (Claude,
> ChatGPT…):
>
> ```text
> Help me install Sténo on my computer. Read this guide and follow it step by step:
> https://raw.githubusercontent.com/NakileSolutions/Steno/main/docs/install-with-an-ai-assistant.md
> ```

## Why there is more to it than installing an app

Sténo does not contain an AI of its own for its main features: it drives the AI **command-line
tool** (CLI) of a subscription the person already has, such as Claude Code (`claude`) for a
Claude plan or Codex (`codex`) for a ChatGPT plan. Using Claude or ChatGPT in a browser or in
their desktop app is **not enough**: the CLI must be installed on the computer and **signed in**
there. That is the step most people miss, and the reason most installs fail.

So the whole install is:

1. check the computer;
2. pick the agent (from the subscription the person already pays for);
3. install that agent's CLI and make sure the terminal finds it;
4. sign in to it, and check that it answers;
5. install Sténo;
6. open Sténo and go through its setup assistant.

## How to work with the person

- Answer in the person's language. Avoid jargon; when a word is unavoidable ("terminal",
  "command"), explain it once in plain words.
- **One step at a time.** Give one command, say what it does in one sentence, say what they
  should see, and wait for them to tell you (or paste what they see) before the next step.
- **If you can run commands on their computer** (Claude Code or Cowork in the Claude desktop
  app, the Codex app, any agent with a shell), run the checks and installs yourself, but hand
  over to the person for everything interactive: signing in (it opens a web page), typing their
  computer password (`sudo`, the macOS keychain), and the macOS permission dialogs. Tell them
  exactly what will appear and which button to click.
- **If you cannot run commands** (a plain chat), the person runs each command in the Terminal:
  - macOS: press ⌘ Space, type `Terminal`, press Enter;
  - Ubuntu / Debian: press Ctrl Alt T (or search for "Terminal" in the applications).

  They paste the command (⌘ V on macOS, Ctrl Shift V in a Linux terminal), press Enter, and copy
  back what is printed if something looks wrong. Tell them that nothing appears while they type
  a password: this is normal.
- **Never** ask for a password, token, API key or sign-in code in the chat. Never suggest
  disabling security features (Gatekeeper, the signature check of the installer, the company
  antivirus or VPN). Do not change anything on the computer that these steps do not need.
- A **work computer** may forbid installing software or using these tools: if a step is
  refused by a company policy (a blocked site, "operation not permitted", an install that needs
  an administrator they are not), say so plainly and suggest asking their IT department, rather
  than working around it.

## Step 1: check the computer

```bash
uname -sm
```

- `Darwin arm64`: a Mac with Apple Silicon (M1 or later). Also check the macOS version with
  `sw_vers -productVersion`: it must be **14.2 or later** (macOS Sonoma 14.2, Sequoia, Tahoe…);
  otherwise the person must update macOS first (System Settings → General → Software Update).
- `Linux x86_64`: check it is Ubuntu 22.04 or later, or Debian 12 or later:
  `grep PRETTY_NAME /etc/os-release`.
- `Darwin x86_64` (Intel Mac), `Linux aarch64`, or another Linux distribution: there is no
  ready-made package. Sténo has to be built from source, which is a developer task: point the
  person to the README's "Step by step, for scripts and AI agents" section and stop here unless
  they are comfortable with it.

Also check about 3 GB of free disk space (`df -h ~`).

## Step 2: pick the agent

Ask which AI subscription the person **already pays for**, personally or through work:

| Subscription | Agent CLI to install | Command |
|---|---|---|
| Claude (Pro, Max, Team, Enterprise) | Claude Code | `claude` |
| ChatGPT (Plus, Pro, Business, Enterprise, Edu) | Codex | `codex` |
| Google AI (Gemini) | Gemini CLI | `gemini` |

If they have both Claude and ChatGPT, prefer **Claude Code**: it is the agent Sténo supports
best (it can also use the person's connectors, such as Jira or Slack, read-only). A free plan
is usually not enough for regular use. With a work account, the organisation may have to allow
the CLI first: if signing in is refused in step 4, that is the likely reason.

No subscription at all? Sténo can still transcribe, and it can write summaries with a **local
AI model** that runs offline on the computer (Settings → AI agent → Local AI, in Sténo, after
step 5); spoken questions and searches need an agent. Skip to step 5 in that case.

## Step 3: install the agent's CLI

First check whether it is already there (replace `claude` by `codex` or `gemini`):

```bash
command -v claude || ls ~/.local/bin/claude
```

If a path is printed, skip to step 4.

### Claude Code

```bash
curl -fsSL https://claude.ai/install.sh | bash
```

It installs `claude` in `~/.local/bin`. If the download is blocked (a company network) and
Homebrew is installed (`command -v brew`): `brew install --cask claude-code`. Last resort, if
Node.js 18 or later is installed (`node --version`): `npm install -g @anthropic-ai/claude-code`.

### Codex

On macOS with Homebrew (`command -v brew`): `brew install --cask codex`. Otherwise, with Node.js
18 or later (`node --version`): `npm install -g @openai/codex`. Neither available: check the
current instructions at <https://github.com/openai/codex> (the releases page has ready-made
binaries); do not make the person install Homebrew or Node.js just for this unless they agree.

### Gemini CLI

With Homebrew: `brew install gemini-cli`. Otherwise, with Node.js 20 or later:
`npm install -g @google/gemini-cli`.

### Make sure the terminal finds it

Open a **new** Terminal window (the old one does not see new folders) and run
`claude --version` (or `codex --version`, `gemini --version`). If the answer is
`command not found` but the file exists (`ls ~/.local/bin/claude`), add that folder to the
terminal's search path:

```bash
# macOS (zsh, the default shell)
echo 'export PATH="$HOME/.local/bin:$PATH"' >> ~/.zshrc
# Ubuntu / Debian (bash)
echo 'export PATH="$HOME/.local/bin:$PATH"' >> ~/.bashrc
```

Then open a new Terminal window and try `--version` again. (Sténo itself also looks in the usual
folders, `~/.local/bin`, Homebrew, npm, even when the terminal does not.)

## Step 4: sign in, and check that the agent answers

Signing in opens a web page in the browser: **the person must do it themselves**, in the
Terminal (an assistant running commands in the background cannot complete it).

- **Claude Code**: run `claude`. On first start it asks for a text style, then how to sign in:
  choose **"Claude account with subscription"**, sign in in the browser page that opens, come
  back to the Terminal, accept the prompts, then type `/exit` and press Enter.
  If it asks "Do you trust the files in this folder?", answer yes (it is their home folder).
- **Codex**: run `codex login` and choose **"Sign in with ChatGPT"** in the browser page. On a
  computer where the browser page cannot come back to the terminal, use
  `codex login --device-auth` and follow the code it shows.
- **Gemini CLI**: run `gemini`, choose **"Login with Google"**, then type `/quit`.

Then check that the agent really answers, without any interaction (this is exactly how Sténo
will call it):

```bash
claude -p "Reply with the single word OK"
codex exec --skip-git-repo-check "Reply with the single word OK"
gemini -p "Reply with the single word OK"
```

(Only the line for their agent.) The answer must be `OK`. Common problems:

| What is printed | What to do |
|---|---|
| `Not logged in`, `Please run /login`, `401`, `authentication` | sign in again (above) |
| `Invalid API key` (Claude) | an `ANTHROPIC_API_KEY` variable overrides the subscription: check `echo $ANTHROPIC_API_KEY`; if set, ask the person where it comes from before removing it |
| usage limit, quota, `429` | the plan's limit is reached, or the plan does not include the CLI: wait, or check the plan |
| certificate, `self-signed`, `ECONNRESET`, timeout | the company network intercepts the connection: their IT department has to allow it |
| "your organization has disabled…" | the work account does not allow the CLI: ask the account administrator |

Do not go on to step 5 until the agent answers `OK`.

## Step 5: install Sténo

```bash
curl -fsSL https://raw.githubusercontent.com/NakileSolutions/Steno/main/scripts/install.sh -o install.sh && sh install.sh
```

This downloads the installer from GitHub (the shorter `https://getsteno.app/install` gives the
same installer, but a new website may be blocked by a company network). The installer
downloads the latest release, **checks its signature**, and installs nothing if the check fails.
It takes a few minutes (it also downloads the speech models, about 700 MB).

What the person will see:

- **macOS**: a dialog asking to let `codesign` use the "Steno Local Signing 2" key, asking for
  the computer's login password. Type it and choose **"Allow"** (not "Always Allow"). It
  installs `/Applications/Steno.app` and the `steno` command in `~/.local/bin`.
- **Ubuntu / Debian**: the Terminal asks for their password (`sudo`) to install the package.
  If `ssh-keygen is needed` appears: `sudo apt install openssh-client`, then run the install
  command again.

Success ends with `✅ Sténo X.Y.Z is installed`. Any other ending: read the README's
troubleshooting table ("Step by step, for scripts and AI agents") for the message shown.

Then check what is still missing:

```bash
~/.local/bin/steno doctor    # macOS
steno doctor                 # Linux
```

It lists the agent found, the speech models and the permissions. Missing permissions are
normal at this point: they are granted in the next step.

## Step 6: open Sténo

- macOS: `open /Applications/Steno.app` (or from Launchpad / the Applications folder). Sténo
  lives in the **menu bar**, at the top right of the screen: its window opens from there.
- Linux: "Sténo" in the applications menu.

The setup assistant opens. Guide the person through it:

1. **Permissions** (macOS): microphone, then system audio recording (so Sténo hears the other
   people in a call), optionally accessibility. macOS shows its own dialogs or opens System
   Settings: they must switch Sténo on there themselves. If a switch was refused by mistake:
   System Settings → Privacy & Security → the matching item → enable Sténo.
2. **Agent**: pick the one signed in at step 4 and test it. The test should succeed, since the
   same check passed in the Terminal.
3. The rest (repositories, connectors, wake word, voice test) is optional and can be skipped.

To try it: start listening from the menu bar, talk for a minute, stop. A transcript and a
summary appear in the meeting's page.

## If something is still wrong

Run `steno doctor` again and read its advice: each line says what is missing and how to fix it.
If the problem remains, the person can open an issue at
<https://github.com/NakileSolutions/Steno/issues> with what `steno doctor` prints. Issues are public:
have them remove anything personal (names, folder paths) before posting.
