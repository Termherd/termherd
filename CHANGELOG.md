# Changelog

All notable changes to this project will be documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/)
and the project uses [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Changed (TermHerd is now Termute)

- **Breaking:** the application is renamed, and nothing is migrated or
  aliased. Entries below this release keep the name they shipped under.
  - The binaries are `termute` and `termute-mcp`, the application is
    `Termute.app`, and its identifier is `dev.termute`: a new application to
    the system, so remove the old one by hand.
  - Data lives in `~/.termute`. `~/.termherd` is neither read nor moved; copy
    `settings.json`, `layout.json` and `metadata.json` across to keep them.
  - Every `TERMHERD_*` environment variable is now `TERMUTE_*`.
  - Deep links use `termute://`; `termherd://` is no longer registered.
  - The MCP server is named `termute`, so a client sees its tools as
    `mcp__termute__*` and must grant them again.

### Fixed (a dead pane says it is dead)

- A pane whose shell exited with a failure kept its cursor and looked alive.
  It now ends with `[process exited with code N. Press Enter to close]`, and
  Enter closes it. Under `cmd.exe` a bare `exit` after a failed command is
  such an exit.

### Added (`termute mcp-proxy` for Antigravity and non-`--mcp-config` CLIs)

- Added the `termute mcp-proxy` subcommand, a stdio-to-HTTP bridge that reads
  `TERMUTE_MCP_CONFIG` (exported into every agent session's PTY environment,
  pointing at the per-session `0600` config file) and forwards JSON-RPC to the
  parent instance's live bridge. Registering `termute mcp-proxy` once in `agy`
  gives Antigravity sessions launched from Termute all live workspace tools;
  outside Termute, it serves `settings.json` tools with explicit `initialize`
  instructions explaining why the live tools are unavailable.

### Changed (a polished chrome)

- A sidebar title takes the whole row at rest, the room its hidden buttons
  kept empty included; the buttons cut it shorter only under the pointer.
- A project's name lines up with its sessions' titles, its ☆ moved after the
  name; a long name is cut to leave the buttons in view. The `… more` line,
  a search's matched line and an empty repository's hint line up too.
- The document pane's buttons read **Save** and **Close**, its notes `Saved`
  and `• Modified`, without the floppy-disk emoji.
- The tab menu's heading starts where its entries do, and a pane's border
  takes the same 4 px corner as a tab.

### Changed (larger, steadier text sizes)

- The interface's text takes four sizes instead of eight: 11 for secondary
  lines, 13 for what you read, 15 for project names and panel titles, 40 for
  the welcome title. Sidebar rows grow from 11 to 13 and tab titles from 12
  to 13, so a long title is cut a little sooner.
- **Titles only** and **Show archived** sit side by side under the search
  box, giving the session list one more row.

### Changed (the terminal follows the theme)

- With no `terminal.colors.scheme` set, the terminals take the interface
  theme's colours: the scheme of the same name, `catppuccin-latte` under
  `light`, `gruvbox-light` under `kanagawa-lotus`, and the built-in palette
  under `dark` and `ferra`. A light theme no longer frames a dark terminal.
  Picking a theme recolours the open terminals. A scheme you set still wins;
  the panel's first terminal-colours entry is now `Same as theme`.

### Changed (a quieter sidebar)

- A sidebar row shows its title, and its ★ when starred. The star, reveal,
  rename and archive buttons, and a repository's ✕, appear under the pointer,
  on the hovered row.
- A sidebar title uses the whole width its row leaves, and ends in `…` only
  where it no longer fits, instead of after a fixed number of characters. A
  session's message count stays at the end of its row, whatever the title's
  length. Favorites, Plans & memory and the search's matched line fit the same
  way.

### Added (Antigravity `agy` launch, discovery, and provider badge)

- Termute detects installed agent CLIs at startup and shows a `▾` picker beside
  `✳` on each sidebar project row when `agy` is available, letting you start a
  fresh Antigravity (`✦`) session in that repository (#550, #551).
- Local Antigravity conversations in `~/.gemini/antigravity-cli/` are discovered
  read-only from `conversation_summaries.db` and incrementally indexed from
  `transcript.jsonl` into the sidebar alongside Claude sessions, marked with
  `✦` and resumable on click (#160).
- Antigravity tabs display the `✦` kind mark (without a misleading activity dot
  while live activity is unmonitored) and show `Antigravity` in their hover
  card; `open_session` over MCP now also accepts `kind: "antigravity"` (#551).

### Added (a session waiting for you is hard to miss)

- A tab whose session waits for you is tinted red while another tab is
  active, and in a split the waiting pane gets a red frame.
- The tab strip ends with *N waiting*, and on macOS the Dock icon shows the
  count. A click on the count, or the new `next-attention` action
  (`mod+shift+a`), goes to the next waiting session (#602).

### Added (shortcuts shown where their action is offered)

- Each tab menu line ends with its shortcut, and the sidebar's *Hide* and
  settings tooltips and the search box's placeholder carry theirs. They follow
  your `keys` overrides, and macOS spells them with symbols (`⇧⌘R`) (#600).
- The welcome pane and the quit prompt count in real plurals: *1 session in
  1 project*, *1 open session will be force-stopped*.

### Added (`TERMUTE_DATA_DIR`, and `CLAUDE_CONFIG_DIR` honoured)

- Termute now reads `CLAUDE_CONFIG_DIR`, as Claude Code does: with Claude's
  data moved elsewhere, the sidebar lists its sessions instead of reporting
  an unreadable `~/.claude/projects`.
- `TERMUTE_DATA_DIR` moves Termute's own files (settings, layout, log,
  bridge file) out of `~/.termute`, for the GUI and `termute-mcp` alike,
  without changing the home the shells see (#577).

### Added (double- and triple-click, by hand and over MCP)

- A triple-click in a terminal selects the whole line, every row a long line
  wrapped onto, as a double-click selects the word, path or link under the
  pointer; with `terminal.copy_on_select` on, both copy it, the line without
  its line break (#581).
- `mouse_in_session` takes a `click_count` (`1` default, `2`, `3`) on a
  `click` or a `press`, so an agent can double- or triple-click: at a shell it
  selects what the same clicks by hand would, and a program reading the mouse
  is sent that many clicks. A count outside `1` to `3`, or on another kind, is
  rejected (#492).

### Added (reveal a session in the file manager)

- Two actions, unbound by default: `reveal-session-dir` opens the focused
  pane's working directory in Finder, Explorer or the Linux file manager, and
  `reveal-transcript` shows the focused Claude's `.jsonl` transcript selected
  there (on Linux, its folder opens). Both are in the tab menu, and each
  sidebar row has a `↗` button that reveals its transcript. The tab menu also
  gains *Send to Claude Desktop*. On Linux, where Claude Desktop does not run,
  that entry is left out and `send-to-desktop` answers `no-surface` (#346).

### Changed (rename and colour a Claude at work)

- Renaming or recolouring a Claude tab no longer waits for Claude to finish
  its turn: the keymap, the tab menu, the colour list and the MCP
  `rename_tab` and `claude_command` tools now type `/rename` and `/color`
  into a busy Claude, which applies them mid-turn and keeps a message you
  queued during the turn. A dialog, a draft in Claude's prompt or a prompt
  off screen still refuse, and `/desktop` still waits for Claude to be idle.
  An MCP client that matched the refusal `the session is busy, not idle at
  its prompt` for a rename or a colour no longer receives it (#379).

### Fixed (before Claude Code's first run)

- With no `~/.claude/projects` yet, the sidebar shows *No sessions found.*
  instead of `Scan failed: projects directory not readable`. When Claude Code
  creates the directory, its first session appears without a restart (#579).

### Fixed (a legible save note in the document editor)

- The editor's *Saved*, *Modified* and error notes are shaded to read as
  text on every theme. They used fixed colours that fell to about 2:1 on a
  light theme, and the red error to 4.2:1 even on Dark.

### Fixed (no console window beside Termute on Windows)

- Launching Termute from Explorer or the Start menu on Windows 11 24H2 or
  later no longer opens a console window next to it; older Windows versions
  still do. A release build on Windows now logs to
  `%USERPROFILE%\.termute\termute.log`, set aside as `termute.log.old` at
  the first launch after it reaches 5 MB. `termute mcp-config` is unchanged,
  in every shell (#405).

### Fixed (Windows panes know their Claude)

- On Windows, Termute now finds the Claude running in a pane, by walking the
  process tree below the pane's shell. `copy-agent-name` copies its agent
  name, the tab hover card shows its `Agent:` line, and `list_sessions` /
  `snapshot` report its `pid`, peer name and session id instead of `null`.
  Closing a shell tab there also asks first while a Claude typed into it by
  hand still runs (#357).

## [0.1.0-prerelease.6] - 2026-11-08

### Fixed (a long Claude command submits on the first Enter)

- A confirmed `/rename` long enough for Claude Code to read as a paste now
  submits on its own, instead of waiting with "Removed 1 invisible character
  · review and press Enter to send". TermHerd clears the prompt, types the
  line and presses Enter as three separate writes (#439).

### Added (attach to the live bridge from outside)

- A client TermHerd did not launch — a script, an editor, the terminal you
  started TermHerd from — can now reach the live MCP bridge. Opt in with
  `"mcp": { "attach": true }` in `settings.json` (or
  `TERMHERD_MCP_ATTACH=1` for one launch); the running instance then
  publishes its endpoint to an owner-only `~/.termherd/bridge.json`, and
  `termherd mcp-config` prints the `mcpServers` snippet for it after
  checking it still answers. `"never"` refuses the exposure even against
  the environment variable. Off by default, since the bridge can type into
  a terminal. TermHerd's log now goes to stderr (#267).

### Added (a Claude session in a new git worktree)

- *New Claude session in a worktree*, in the tab menu and as the unbound
  `new-claude-session-in-worktree` action, adds a git worktree under the
  repo's `.claude/worktrees/` on a new branch and opens a fresh Claude
  session in it, so parallel sessions on one repo no longer share a checkout.
  The session joins the repo's sidebar row; a `git` failure is said under the
  tab strip (#422).

### Fixed (the sidebar no longer goes stale)

- Session colours, titles and new sessions reach the sidebar even when the
  filesystem watch stays silent, as macOS FSEvents can: the sidebar rescans
  on its own every ten seconds, skipped while a scan is already running. A
  session writing its transcript non-stop refreshes it at least every two
  seconds instead of waiting for a pause, and a watcher error is now logged
  instead of dropped (#377).

### Changed (tab jumps leave Ctrl+digit to the shell on Windows and Linux)

- On Windows and Linux, jumping to tab 1–9 is now `Alt+1` … `Alt+9`, as in
  GNOME Terminal and Konsole, instead of `Ctrl+1` … `Ctrl+9`, which reach the
  program in the pane again. macOS keeps `Cmd+1` … `Cmd+9`. To keep the old
  chords, set `"activate-tab-1": "ctrl+1"` and so on in the `keys` section
  of `settings.json`. A test now holds every Windows and Linux default off
  the bare `Ctrl` chords a shell's line editor reads, short of two recorded
  exceptions: `Ctrl+V` paste on Windows and `Ctrl+-` zoom-out (#323).

### Fixed (a missing temp dir)

- termherd creates its temp dir (`TMPDIR`, or `TMP` / `TEMP` on Windows) when
  it is missing, and logs a warning naming it. Without it, the
  single-instance lock went off silently, so a second termherd could start,
  and a Windows build was seen to hang before showing its window. A temp dir
  that cannot be created is named in a warning instead of failing in
  silence (#441).

### Security (captures are private)

- Captures and screencasts are readable only by you: `~/.termherd/captures/`
  is `0700` (an existing one is tightened on the next capture) and every
  JSON, PNG and GIF in it is `0600`. A doc saved from the doc editor keeps
  its own mode instead of taking the default one through its temp copy, and
  a new one is created `0600` (#288).
- A capture masks the secrets its terminal text shows before writing the
  dump: AWS keys, `sk-…` API keys, GitHub tokens, `Bearer` tokens and PEM
  private keys become `[redacted]`. On by default; `"capture": { "redact":
  false }` in `settings.json` turns it off (#288).
- `~/.termherd/captures/` keeps only the newest 50 captures: older ones are
  deleted after each capture or screencast. Only files TermHerd named are
  ever touched (#288).

### Fixed (closing a shell running a program asks first)

- Under the default `confirmWhenActive`, closing a tab or quitting now asks
  while a shell runs a program in front of it (`vim`, `less`, `htop`, a long
  `make`), even when its status reads `idle`. macOS and Linux read which
  process owns the terminal; Windows counts a program on the alternate
  screen (#143).

### Fixed (a dead key shows its pending character)

- A dead key (`^`, `¨`, `` ` ``, `~` on a French layout) shows its pending
  character underlined at the cursor until the next key completes it, as
  other macOS terminals do. It clears on the commit, on Escape, and when the
  window or the terminal loses focus (#322).

### Fixed (a multi-line paste asks before it runs line by line)

- A paste holding a line break into a terminal that did not turn bracketed
  paste on — `sh`, `cmd.exe` — now waits for a prompt naming the tab and the
  line count, instead of running each line as it arrives. **Paste** sends the
  text unchanged, **Cancel** drops it. Over MCP the prompt is the
  `paste-confirm` overlay. Single-line pastes, and pastes into Claude Code or
  any program using bracketed paste, are unchanged (#291).

### Fixed (Meta and cursor keys send what xterm sends)

- The arrows, Home and End send `ESC O A`-style sequences once a program
  switches to application cursor keys, as vim and less expect; modified
  arrows keep their `ESC [ 1 ; <mod>` form (#321).
- Meta reaches more keys: <kbd>Meta</kbd>+<kbd>.</kbd> sends `ESC .`,
  <kbd>Meta</kbd>+<kbd>Shift</kbd>+<kbd>B</kbd> `ESC B`,
  <kbd>Ctrl</kbd>+<kbd>Meta</kbd>+<kbd>B</kbd> `ESC ^B` and
  <kbd>Meta</kbd>+<kbd>Space</kbd> `ESC` and a space. They used to drop the
  `ESC`, the Shift or the Meta. On macOS, Space follows the Option side like
  a letter: the composing side keeps its plain space (#321).

### Fixed (a doc save lands on the doc it wrote)

- A doc keeps its `• modified` mark when you type while its save is in
  flight, so closing it still asks before losing those keystrokes. A save
  that answers after you moved to another doc no longer marks that doc
  `saved` nor changes its on-disk baseline (#384).

### Fixed (Plans & memory lists an added repo's CLAUDE.md)

- *Plans & memory* lists the `CLAUDE.md` of a repo added to the sidebar
  before it has any session, as soon as it is added, and drops it when the
  repo is forgotten. It used to wait for the repo's first session (#444).

### Fixed (a read after a wait shows what the status reported)

- Over MCP, a `read_terminal` after `wait_for_status`, and the text
  `prompt_in_session` returns, show at least the output that produced the
  status waited for. A read right after an `idle` could still show Claude's
  spinner, one screen behind (#436).

### Added (the tab strip comes back at launch)

- Quitting writes the tab strip to `~/.termherd/layout.json`, and the next
  launch reopens it: tabs in order, splits with their ratios and focused
  pane, tab names and colours, parked tabs, and the tab you were on. Each
  pane restarts in its directory; a Claude pane resumes its conversation
  (#421).

### Fixed (a long Claude command is submitted)

- A confirmed Claude command with a long argument, such as a `/rename` to a
  long name from the tab menu or MCP `claude_command`, is submitted. Claude
  Code used to read the line and its Enter as one paste, and waited for a
  second Enter. Enter now follows the line after a pause, as
  `run_in_session` and `prompt_in_session` already did (#439).

### Fixed (a TermHerd started from a Claude session)

- A TermHerd started from inside a Claude Code session no longer passes that
  session's identity (`CLAUDECODE`, `CLAUDE_CODE_SESSION_ID`, `CLAUDE_PID`,
  its messaging socket, …) to every pane. A Claude launched in such a
  TermHerd now writes its session file again, so its agent name, hover card
  and MCP identity are found (#356).

### Fixed (the tab menu says why *Tab colour…* is unavailable)

- On a Claude tab that cannot take `/color` right now — busy, a draft in its
  prompt, or the view scrolled off the prompt — the tab menu lists
  *Tab colour…* greyed out with the reason, instead of hiding it. Over MCP,
  `enter` on it reports `refused` with the reason and keeps the menu open
  (#373).

### Fixed (the active tab's status dot reads on its fill)

- The status dot on the active tab is shaded against that tab's fill rather
  than the window background, so it keeps 3:1 contrast on every theme. On
  stock Dark a busy dot sat near 2.5:1 on the blue chip, on Dracula near
  1.3:1 (#382).

### Security (the live bridge checks Host and Origin itself)

- The MCP live bridge refuses, with a 403, a request whose `Host` or `Origin`
  is not `127.0.0.1`, `localhost` or `[::1]` on its own port. It used to rely
  on the MCP library's default Host check, and checked no Origin (#293).

### Fixed (the session scan stays inside `~/.claude/projects`)

- The sidebar's scan no longer follows a symlink under `~/.claude/projects`,
  so a link there can no longer surface another file's content in the sidebar
  and search. A transcript over 256 MiB is read as its first and last 128 MiB
  instead of whole, and titles, slugs, version, model and effort are cut to
  120 characters (#290).

### Fixed (zoom in with Cmd/Ctrl + Shift + `+`)

- <kbd>Cmd</kbd>+<kbd>Shift</kbd>+<kbd>+</kbd> (<kbd>Ctrl</kbd> off macOS)
  zooms in on QWERTY and AZERTY. It used to reach the terminal, and Claude
  Code's prompt with it: a press names its key before Shift, so it arrived as
  `mod+shift+=`, which nothing bound. Zoom-in now binds `mod+=`,
  `mod+shift+=` and `mod+plus` (the keypad `+`). The never-matching
  `mod+shift+plus` default is gone, and so is `alt+shift+plus` from
  `split-vertical`, which keeps `alt+shift+=`. A `settings.json` override
  spelling `shift+plus` for the main-row key should write `shift+=` (#370).

### Added (more keys in chords and in the terminal)

- Chords can name `pageup`, `pagedown`, `insert`, `delete`, `backspace`,
  `space` and `f1` to `f12`, in `settings.json` and over MCP `press_keys`.
  The `shift+insert` paste example in the docs now works (#324).
- F1 to F12 and Insert reach the terminal with their xterm sequences: htop's
  F10, mc's function-key bar and vim mappings receive them. They used to
  send nothing (#321).

### Fixed (double-click selection of a path or URL)

- A double-click on a path or URL selects what a link click opens: a
  sentence's closing `.` and a compiler's trailing `:` are left out, a `:42`
  suffix is kept, a URL's `?query` is included and an OSC 8 label selects
  whole. It used to take the raw run of path characters (#442).

### Fixed (Ctrl+Space in the terminal)

- Ctrl+Space sends NUL, which Emacs reads as set-mark and zsh's
  `set-mark-command` expects. It used to type a plain space.

### Added (parking a tab)

- Park a tab with the tab menu's *Park tab* or the new `toggle-park-tab`
  action (no default chord): it shrinks to its status dot and kind mark at the
  strip's end and leaves the tab cycle, its sessions still running. Selecting
  it, dragging it back, or a session in it asking for attention unparks it.
  The MCP `snapshot` reports `parked` per tab (#353).

### Changed (the live bridge explains how its tools combine)

- An agent connecting to the live MCP bridge now reads how to use it: address
  sessions by handle, act then wait (`busy` before `idle`) then read, never
  poll `snapshot`, and take a screenshot last. It used to say only that it
  would "later" drive sessions, which it has done for months. `press_keys` no
  longer claims that `escape` cannot leave a session rename.

### Added (termherd:// links in the terminal)

- A `termherd://` URL in terminal output is a link: Cmd/Ctrl+hover underlines
  it, Cmd/Ctrl+click hands it to the OS.

### Added (opening a tab from a termherd:// link)

- `termherd://open?repo=<absolute path>` shows the tab working in that repo,
  or opens a shell there. A link never types into a session nor starts
  Claude, and anything else is refused. The macOS `.app`, the `.deb` and the
  Windows installer register the scheme; a link reaching a second launch is
  handed to the running instance (#446). A release from before this one, still
  running, never reads the hand-over: quit it first.

### Changed (a second instance on Windows and Linux)

- The single-instance lock follows the temp directory on Windows and Linux, as
  it already did on macOS: a build started with its own `TMP` (Windows) or
  `TMPDIR` (Linux) runs beside the one you use. A running older release does
  not see a newer build, nor the reverse; quit one before starting the other.

### Added (pick which Option key is Meta)

- On macOS the right Option key now types what the layout composes, such as
  `|` with ⌥⇧L on a French layout, while the left one stays Meta (⌥B / ⌥F move
  by word). `terminal.option_as_meta` picks the side (#59).

### Added (⌘M minimizes)

- On macOS a Window menu gives ⌘M its *Minimize*, with Zoom beside it (#114).

### Added (every iced theme, with matching terminal colours)

- The interface theme offers all 22 iced themes, and 14 new terminal schemes
  share their names (from alacritty-theme). Status dots and `/color` marks
  are shaded per theme to stay legible.

### Added (emoji from the Character Viewer)

- On macOS, Ctrl+Cmd+Space opens the Character Viewer from a new Edit →
  *Emoji & Symbols* menu item, instead of typing a space into the terminal,
  and a character picked there now reaches the tab and session rename fields
  as well as the terminal (#349).

### Added (a notification click opens its tab)

- Clicking a desktop notification raised by a tab brings TermHerd forward on
  that tab and pane, restoring a minimised window first. An open prompt keeps
  its screen. Confirmed by a real click on macOS; Linux and Windows are read
  from the notification libraries' sources (#352).

### Added (a richer tab hover card)

- The tab hover card shows the model and effort, the Claude Code version and
  how long its first pane has run, beside the agent name (#344).

### Added (Claude's `/color` on tabs)

- A Claude tab is outlined, and its sidebar row marked, in the colour its
  `/color` set, read from the session's transcript; the hover card names the
  colour (#342).

### Added (MCP background tabs)

- `open_session` and `close_pane` take `background: true` to open a tab or
  close a pane without moving the user's focus, and every `open_session` reply carries
  `opened_handle` (#363).

### Added (the tab follows Claude's name)

- A Claude tab takes the name Claude gives its session, and renaming a Claude
  tab asks Claude to `/rename` rather than overriding it (#119).

### Added (typed slash commands)

- termherd can type a confirmed slash command into an idle Claude session —
  `send-to-desktop`, and the MCP `claude_command` tool — behind a prompt that
  shows the exact line first (#337).

### Added (earlier, since 0.1.0-prerelease.5)

- A tab shows its kind beside its status dot rather than in its title (#341).
- The MCP snapshot reports each Claude pane's pid, peer name and session id
  (#333).
- A settings panel, live reload of `settings.json`, and the options on the
  live bridge (#292, #297, #298).

### Fixed (a Claude session read idle for an instant mid-turn)

- A Claude session no longer reads `idle` when Claude Code shows its idle title
  for a moment between two busy stretches, as when a background subagent's
  result restarts the agent: the title has to stand for 150 ms first. A wait on
  `idle` no longer settles mid-turn (#427).

### Fixed (a newline sent over MCP did not submit to Claude Code)

- `run_in_session` and `prompt_in_session` send a trailing newline as Enter,
  so it submits in Claude Code as it does in a shell (#426).

### Fixed (prompt_in_session answered before the prompt ran)

- `prompt_in_session` waits for the session to start on the prompt before
  waiting for it to settle, instead of reporting the status from before it
  (#427).

### Fixed (a burst of output held memory and drew late)

- A burst of terminal output no longer holds hundreds of megabytes or draws
  seconds late (#414).

### Fixed (the test suite reset a developer's favorites)

- Running the test suite no longer rewrites `~/.termherd`, which reset
  favorites, folded projects and window bounds at the next launch (#407).

### Fixed (the bridge token written through a planted file)

- The live bridge's token file is created afresh, never written through a
  file or symlink another user planted in a shared `/tmp` (#284).

### Fixed (quitting lost a modified doc's edits)

- Quitting TermHerd with unsaved doc edits now asks first, and the quit
  prompt names the doc beside the sessions it stops. It asks under every
  `close.app` policy, `noConfirmation` included (#385).

### Fixed (a modified doc closed without asking)

- Closing the doc editor with unsaved edits — its `✕ close` button or
  Escape — or opening another doc over it now asks before discarding them;
  Escape at the prompt goes back to the editor (#248).

### Fixed (a tab drag lost off the strip)

- A tab drag stays alive when the pointer leaves the tab strip (#348).

### Added (pick a tab's colour)

- The tab menu's *Tab colour…*, or a `pick-tab-color` action (unbound by
  default), opens a list of the eight colours Claude's `/color` takes, and
  *None*, over the focused tab. On a Claude tab the pick is typed as
  `/color <name>` behind the slash-command prompt, so Claude keeps the colour
  and the tab shows it once its transcript records it; the list is offered
  only while that Claude is idle with an empty prompt. A shell tab keeps the
  colour itself, until it closes — and so does a Claude tab whose Claude has
  exited, which is no longer typed into as Claude (outside Windows, where
  that cannot be told). The arrows, Enter and Escape drive the list,
  so MCP `press_keys` / `run_action` can too (#343).

### Changed (an agent's key press holds a physical Enter back)

- A slash-command prompt armed through MCP `press_keys` or `run_action` —
  `send-to-desktop`, or a colour picked for a Claude tab — now ignores a
  physical Enter for 600 ms, as one armed by the `claude_command` tool already
  did (#343).

### Added (a context menu on each tab)

- Right-click a tab, or press `open-tab-menu` (⌘⇧M on macOS, Ctrl+Shift+M on
  Windows and Linux), for a menu of what can be done to it: rename, copy its agent
  name (when a named Claude runs in it), a new shell or Claude session beside
  it, split it, close its pane. Each entry runs the keyboard action of the
  same name on the focused tab, which a right-click focuses first. The arrows,
  Enter and Escape drive it, so MCP `press_keys` / `run_action` can too, and
  Enter reports the verdict of the entry it ran (#340).
- A shortcut with Cmd, Ctrl or Alt that is bound to nothing is now logged at
  debug level (`RUST_LOG=termherd=debug`) with the key and modifiers it
  arrived as, so a binding that never fires can be told apart from one that
  never reached termherd.

### Fixed (slash commands refused with Claude's prompt on screen)

- termherd did not find Claude's input prompt on screen, for two reasons:
  Claude Code draws a no-break space after its `❯` prompt marker, where
  termherd expected an ASCII one, and once a session is renamed it writes the
  name into the rule above the prompt, which termherd no longer read as a
  rule. Every slash command termherd types into Claude — the rename, `/color`
  and `send-to-desktop` — was refused with "Claude's input prompt is not on
  screen", and the tab menu left out *Tab colour…* right after a rename
  (#374).

### Fixed (a working Claude read as idle)

- Claude Code 2.1 marks a working session's title with `◐` / `◑` rather than
  a Braille spinner, which termherd did not recognise. A Claude session read
  as idle while it worked, and once Claude's "waiting for your input" ping
  arrived it read as needing attention for good, since only work clears that.
  Every reader of the status was affected: the status dot, `wait_for_status`,
  the close confirmation, and the slash commands offered only to an idle
  Claude, `send-to-desktop` and the rename (#371).

### Added (rename a tab from the keyboard)

- A `rename-tab` action, bound to ⌘⇧I on macOS and Ctrl+Shift+I on Windows
  and Linux, opens the focused tab's inline rename — the field a double-click
  opens, filled with the tab's current name. With no tab open it does nothing,
  and reports `inert` / `no-context` over MCP (#338).

### Changed (fresh Claude sessions start under a known id)

- Every fresh Claude session now starts as `claude --session-id <uuid>`, with
  an id termherd mints, so a new tab knows its conversation from the first
  keystroke rather than only once it is resumed (#336). Its sidebar row, once
  scanned, brings the open tab forward instead of resuming a second copy, and
  its tab hover shows the same session card. An id Claude's own session file
  proves wins, and is kept after Claude exits, so a re-key by `/clear` or a
  plan-accept is followed once termherd next reads that file (a tab hover or a
  sidebar click). Reopening a closed Claude tab resumes the conversation it
  held last when the sidebar lists it, else starts a new one under a new id.
- A resume id outside Claude's charset (or starting with `-`) is no longer
  typed: the tab opens a bare shell instead.
- **The Claude Code CLI floor rises from 1.0.61 to 2.0.73**, an estimate:
  Claude Code's changelog never records when `--session-id` arrived, and
  2.0.73 is the oldest release whose notes show it in use.

### Added (copy a session's agent name)

- A `copy-agent-name` action, unbound by default, copies the peer name Claude
  Code gives the focused session (`termherd-b0`, the name `/list-agents`
  shows), read afresh from `~/.claude/sessions/<pid>.json`. With no Claude in
  front it does nothing, and reports `inert` / `no-context` over MCP. The tab
  hover card gains an `Agent:` line with the same name. Nothing is named on
  Windows, where ConPTY reports no foreground process (#339).

## [0.1.0-prerelease.5] - 2026-09-26

### Fixed (the copy chord no longer overwrites a program's own copy)

- In a pane whose program reads the mouse — Claude Code in full-screen mode,
  vim, lazygit — the copy chord used to write the last text termherd had copied
  over the clipboard, on every press, once anything had been copied anywhere:
  the program's own copy of a drag was silently replaced by stale text (#316).
  The shell no longer keeps a copy cache; the terminal reports whether it holds
  a selection at all (including one scrolled out of view), and the chord asks
  it to copy or does nothing. Over MCP, `copy` with nothing selected now
  reports `inert` / `no-context` in that pane too.

### Fixed (the stdio server could choose what termherd executes)

- `set_option` listed `shell.program` / `shell.args` as writable beside
  `theme` — and their value is what every shell session runs at the next
  launch, so any client of `termherd-mcp` could set it unattended. Both are now
  **read-only** over MCP; `list_options` and the schema resource carry a
  `writable` flag per id, so a model can tell before it tries (#283).
- A value that does not fit an option's kind (a non-array palette, a theme
  outside `dark`/`light`) is now **refused** with a JSON-RPC error and nothing
  is written. It used to be written anyway, with a warning in the answer; that
  `warnings` text is gone.

### Fixed (the mouse reaches a program that reads it)

- A full-screen program with mouse reporting on — Claude Code's `/diff` and
  `/resume`, vim, lazygit, fzf, less, tmux — now receives clicks, drags and
  (when it asked for them) bare moves, in the SGR or X10 encoding it
  negotiated. Only wheel notches were ever forwarded before; a press over such
  a program was consumed as a local text selection and the program never heard
  of it (#155). While a program reads the mouse the terminal draws no selection
  of its own and a right-click reaches the program instead of pasting; hold
  **Shift** to select text out of it, and the link modifier still opens a path
  or URL.
- `mouse_in_session` answers `forwarded` for such a program, beside
  `selection` and `ignored`, and an agent can now drive a mouse-mode TUI
  through the act → wait → observe loop. It rejects a session that has
  exited rather than claiming its terminal did something.
- A drag that leaves the pane still ends with its release, on the border
  cell; a modifier pressed or released mid-drag no longer hands half the
  gesture to the other owner; and motion is reported to the program once
  per cell rather than once per pixel.

### Added (a pointer inside a terminal, over MCP)

- `mouse_in_session` places one mouse event at a **cell** of a session's
  terminal — the pointer counterpart of `run_in_session` (#300). `kind` is
  `press` / `release` / `click` / `drag` / `move`, `col` / `row` are 0-based
  cells of the visible screen, `button` is optional. A cell
  outside the pane's geometry, or an unknown word, rejects the whole call
  before anything applies. The answer's `pointer` field says what the terminal
  did: `selection` (a press then a drag selects the text between them, both
  cells included; a bare click clears it) or `ignored`.
- The event travels the wheel's path end to end (`Event::TerminalPointer` →
  `PtyHost::pointer` → the terminal thread); the gesture rule lives once in
  `core`, read by the shell to answer and by the terminal to place the
  selection with its live offset. It landed before #155 (above) so that fix
  could be verified by the agent that wrote it.

### Added (hidden terminal hyperlinks)

- A link whose label hides its URL — an OSC 8 hyperlink, the way `gh`,
  `ls --hyperlink` and rendered markdown print `#76` over an issue URL — now
  underlines on hover and opens on Cmd/Ctrl+click like a printed URL (#84).
  The `Screen` snapshot carries every hyperlink as a span over its cells, and
  the pointer answers that span before it scans the visible text; a
  hyperlink laid over text that is itself URL-shaped opens the hyperlink.

### Fixed (list_sessions over MCP)

- `list_sessions` answered a bare JSON array, which MCP clients reject on their
  schema check — every call failed before the caller saw a row. The sessions now
  ride in a `sessions` field, like every other tool's answer (#299).
- Every tool now shapes its structured answer at one seam, which refuses
  anything but an object, and a sweep reads the tool list from the router so a
  tool added later cannot slip past the rule.

### Added (a repository in the sidebar, before it has any session)

- A sidebar row is no longer born only from a session. **+ Add a repo** opens
  the native folder picker, and dropping a folder on the window does the same
  thing — a dropped *file* is ignored (#279). The row carries the usual `$` and
  🤖 launch buttons, says `No sessions yet` until it has one, and sorts to the
  top until then. A ✕ takes it back out; it appears only on rows you added,
  since a discovered project has no declaration to drop.
- Hand-added repositories live in `~/.termherd/metadata.json`, beside stars and
  renames. Nothing is written under `~/.claude`.
- Over MCP: `add_repo` and `forget_repo`, answering about the sidebar row —
  membership, not what the window happens to be drawing — and `declared` on
  each project in `snapshot` and in the ⌘⇧S capture.

### Changed (clipboard mouse gestures)

- The two classic terminal clipboard conventions are settings now, both off by
  default: `terminal.copy_on_select` and `terminal.paste_on_right_click` (#36).
  **Copy-on-select changes behaviour.** It was already there and
  unconditional — a drag release and a double-click both copied — so what this
  adds is the *off* position, and off is the default. Set
  `"terminal": { "copy_on_select": true }` to keep what you had. A value that
  is neither `true` nor `false` leaves its own gesture off with a warning
  rather than failing the whole file, like a malformed colour.
- The right-click paste is addressed to the pane **under the pointer**, not the
  focused one, and focuses it; a confirmation prompt refuses it exactly as it
  refuses the paste chord.

### Fixed (copy chord)

- The copy chord reads the terminal's live on-screen selection, and prefers it
  to the cache of the last copied text (#36). The cache was previously the only
  thing it read, and only an automatic copy filled it — so with copy-on-select
  off, a mouse selection could not be copied by any means. Preferring the live
  highlight also fixes the older half of the bug: with a stale cache and a
  fresh selection, the chord used to copy what had been copied before.

### Fixed (nested launches)

- A shell opened by a termherd that was itself launched from a termherd shell
  now starts (#244). The shell integration hands zsh a private `ZDOTDIR`, so
  everything descending from that shell — including another termherd — inherited
  it and read it as the user's own home. Session ids restart at 1 with each run,
  so the inherited directory was usually the *same* one the new session was
  about to write: its generated `.zshenv` sourced itself and the shell died on
  `job table full or recursion limit exceeded` without reaching a prompt,
  leaving its session on `starting`. Where the ids differed it started, but
  replayed another session's hooks and never reached the user's own `.zshrc`.
  A directory termherd generated is no longer replayed from — recognised by its
  name, since a nested instance can run under a different `TMPDIR` — and the zsh
  recipe now exports `TERMHERD_ORIG_ZDOTDIR` beside the private one, so a
  `ZDOTDIR` the user set themselves survives any depth of nesting rather than
  degrading to `$HOME`.

### Fixed (session status)

- Sessions no longer sit on `starting` forever, which made `wait_for_status`
  settle only by expiring and left the close confirmation unarmed for a shell
  (#236). Two independent holes, both reproduced outside termherd on a raw PTY,
  so neither was an artefact of a debug build:
  - **A plain shell had no status source at all.** The fold only understood
    Claude's dialect (glyph titles, OSC 9), and a shell emits none of it. Every
    session now runs with an OSC 133 shell-integration snippet — zsh via a
    private `ZDOTDIR`, bash via `--rcfile`, fish via `--init-command`, each
    replaying the user's own startup files first — and its prompt/command marks
    fold into the same `SessionStatus`. Where the injection cannot apply (an
    unknown shell, an unwritable temp directory) the PTY's foreground process
    group stands in, retired for good by the first mark or Claude signal so it
    can never contradict what the terminal says about itself. The bash and fish
    recipes need a command-line argument, which is never added to the platform's
    *default* program — it would demote the login shell to an ordinary one and
    change which startup files run — so those two are integrated only when the
    shell is named in the settings; zsh needs no argument and always is. ConPTY
    exposes no foreground group, so that fallback is silent on Windows.
  - **The Claude channel was switchable off by the user.** With
    `CLAUDE_CODE_DISABLE_TERMINAL_TITLE` set in `~/.claude/settings.json` the
    CLI emits no OSC title at all — and that `env` block outranks the
    environment termherd spawns with, so exporting the variable back had no
    effect. A Claude launch now passes a private `--settings` overlay, which
    outranks it in turn and merges with (never replaces) the user's settings.
    `--settings` arrived in Claude Code 1.0.61, which the README now states as
    the CLI floor for launching Claude sessions — an older one rejects the flag
    and the launch fails rather than merely losing its status.
- The CLI's own product name (`✳ Claude Code`), which it reports as its title
  until it has something session-specific to say, no longer renames the hosting
  tab — a tab would have traded its project name for the program's.
- A session's private temp files — its shell-integration directory, its mcp
  config with the live bridge's **bearer token**, its settings overlay — are now
  deleted when the session is torn down instead of accumulating for good.

### Added (tab reorder)

- Open session tabs can be reordered by drag-and-drop (#25, FR5). Press a tab
  and drag it onto another slot; the carried tab fades and the drop slot is
  outlined, and the reorder commits on release (a plain click still just
  activates the tab). The order lives solely in `core::Workspace::move_tab` (a
  pure mutator that keeps the active tab pointed at the same tab); the iced tab
  strip holds only transient pointer state, so there is no rival tab tree.

### Fixed (scroll proptest)

- Relaxed the `emitted_lines_never_drift_more_than_one_line` scroll proptest
  (#98): it reconstructed the cumulative input in `f32`, so rounding noise over
  a long delta stream could nudge the drift just past one line (~1e-6) and fail
  a sound accumulator. It now sums in `f64` with a small epsilon; the found
  counterexample is kept as a regression seed.

### Added (search snippet)

- Search results now show *what* matched (#58). A content hit (in a session's
  first prompt, indexed transcript text, or slug) renders the matched line in
  muted text under the session row, windowed around the hit and clipped to the
  sidebar; title-only hits stay single-line. The location is computed by a pure
  `core::browser::content_snippet` returning the line plus the match's byte
  range, unit-tested for content/title/slug hits and long-line truncation.

### Fixed (tab status)

- Tab activity dots (and the focused-terminal badge) stayed frozen on the
  status a session had when it opened (#18). Claude CLI only emits its
  busy/idle/attention OSC status stream when it detects iTerm2 as the host, so
  the PTY adapter now advertises `TERM_PROGRAM=iTerm.app` (with a version) on
  every spawned session. The headless status plumbing was already correct; it
  simply never received any signals to react to.

### Added (terminal links)

- Terminal links are now clickable (#28). URLs in terminal output
  (`http`/`https`/`file`/`ftp`) are detected per row; holding Ctrl/Cmd
  underlines the link under the pointer and shows a hand cursor, and
  Ctrl/Cmd+click opens it in the OS default handler. Detection is a pure
  `core::links` scan (trailing punctuation and unbalanced brackets trimmed);
  the open is a new `Effect::OpenUrl` performed by the shell.

## [0.1.0-prerelease.4] - 2026-06-17

### Fixed (app launch)

- The packaged app (`.app`/`.dmg`, and the bare binary when started from a
  read-only directory) launched nothing with no error message. The
  single-instance lock file was created relative to the working directory,
  which is `/` when launched from Finder — unwritable, so startup aborted. The
  lock now lives at an absolute path under the temp dir, and a lock-creation
  failure no longer prevents the app from starting.

## [0.1.0-prerelease.3] - 2026-06-17

### Fixed

- `F-packaging-ci` (Windows + Intel macOS): the desktop-installer workflow now
  ships **NSIS only** on Windows — WiX/MSI rejects a non-numeric version, so the
  `-prerelease.N` suffix broke MSI packaging and failed the whole Windows job
  (the NSIS `*-setup.exe` itself built fine). Intel macOS (`x86_64-apple-darwin`)
  is now cross-compiled on an Apple-Silicon runner instead of the scarce
  `macos-13` Intel runners, which were queueing for hours.

## [0.1.0-prerelease.2] - 2026-06-17

### Added

- `F-packaging-ci` (desktop installers): GUI installer bundles to complement
  the existing cargo-dist bare-binary pipeline. A `cargo-packager` config
  (`[package.metadata.packager]` in `crates/app/Cargo.toml`) plus a generated
  app icon set (`crates/app/icons/`, all derived from `icon.svg` via
  `generate.sh`) and a new `.github/workflows/package.yml` build macOS
  `.app`/`.dmg`, Windows `.msi`/`.exe` (NSIS) and Linux `.deb`/`.AppImage` on a
  per-target matrix and attach them to the GitHub Release that `release.yml`
  creates (poll-then-upload, so the two workflows never race to create the
  release). The macOS `.app` and `.dmg` paths are verified locally; bundles are
  unsigned for now (signing/notarization pending certificates, OQ5). The README
  gains an **Install** section.
- `F-plans-memory` (M3, read-only first slice): browse and view Claude's plans
  (`~/.claude/plans/*.md`) and memory files — the global `~/.claude/CLAUDE.md`
  and each project's `CLAUDE.md` — from a "Plans & mémoire" section in the
  sidebar. Clicking one loads it off-thread and shows it read-only in the main
  pane (✕ returns to the terminal); the doc list refreshes on each scan so
  project memories appear once their paths are known. A new `docs` file adapter
  lists and reads. Editing — and the `~/.claude` write-scope change it needs —
  is a deliberate follow-up.
- `F-session-metadata` (M3): a star / archive / custom-title overlay on the
  read-only Claude sessions, persisted to `~/.termherd/metadata.json` (we never
  write under `~/.claude`). The browser pins starred sessions to the top of
  their group, hides archived ones behind an "Afficher les archivées" toggle,
  and shows custom titles. Star (★/☆) and archive (⊟/⊞) are per-row sidebar
  buttons. The overlay is pure in `core` — `SessionMeta`, applied in
  `visible_projects`, behind `ToggleStar` / `ToggleArchive` / `RenameSession` /
  `ShowArchivedToggled` events that emit a `SaveMetadata` effect (default
  entries are pruned, so a toggle-back leaves no noise). Renaming is inline: a
  ✎ button swaps the title for an edit field that commits on Enter (or ✓);
  while it is open the field owns the keyboard, so terminal routing pauses.
- `F-keyboard-shortcuts` (M3): a configurable keymap (FR9). Every shortcut is
  now a `KeyChord -> Action` binding in `core::keymap` (pure, testable):
  human chords (`"ctrl+shift+c"`, order/case-insensitive) parse to a chord,
  platform-aware defaults bind copy/paste/close/search (⌘ on macOS, Ctrl
  elsewhere) plus `Ctrl+Tab` / `Ctrl+Shift+Tab` tab cycling, and the `keys`
  section of `settings.json` overrides any action (one chord or a list).
  Unknown actions and unparsable chords are logged and skipped. The shell
  builds a chord from each key event and runs the bound action, so the
  hard-coded clipboard chords are gone and keyboard tab switching, tab close
  and search focus now work; `split-*` / `focus-next/prev` actions are bound
  as those features land.
- `F-settings` (M3, thin): user settings (FR10) persisted to
  `~/.termherd/settings.json`. A **shell profile** (program + args) is injected
  into the `PtyManager` so each session launches the chosen shell instead of
  the platform default; a **GUI theme** (dark/light) dresses the iced chrome
  (sidebar, tab strip, buttons) while the terminal grid keeps its own colours.
  Every field defaults, so a missing or corrupt file still starts cleanly.
  Window bounds keep their own `window.json` (FR12); an in-app settings panel
  is the full version later, so for now the file is edited by hand.
- `F-builtin-terminal` (M2): clipboard copy/paste shortcuts (FR4). `Ctrl+V` /
  `Ctrl+Shift+V` paste the clipboard into the focused PTY (previously only
  copy-on-select existed, so there was no way to paste at all); the chord
  shadows the raw `^V` control byte, the Windows-terminal convention.
  `Ctrl+Shift+C` copies the current selection — plain `Ctrl+C` stays the
  interrupt signal, as in every terminal. On macOS the Cmd key drives copy
  (`Cmd+C`) and paste (`Cmd+V`) directly, leaving Ctrl free for the interrupt.
  Multi-line paste is handled
  correctly: newlines normalise to carriage returns, and when the application
  has enabled bracketed paste (DECSET 2004, which the `pty` `Screen` now
  reports) the text is wrapped in `ESC[200~`…`ESC[201~` so it lands as one
  block instead of submitting line by line.
- `F-session-tabs` (M3): open sessions are now navigable tabs, not just the
  last-launched terminal. A tab strip above the terminal switches between
  sessions; each chip carries its activity dot (the FR8 tab badge, folded to
  the most urgent status of the sessions it hosts) and a close button. Closing
  a tab kills its session's PTY — the first UI-driven `Effect::Kill` — and
  drops the session from the live registry and its cached screen. The tab tree
  edits are pure in `core` (`Workspace::activate`/`close_tab`, `Tab::sessions`,
  `App::tab_status`) behind `Event::ActivateTab`/`CloseTab`, exhaustively unit
  tested; the shell only renders the strip and forwards clicks. Drag-reorder
  (FR5) and keyboard tab-switching (`F-keyboard-shortcuts`) are not yet wired.
- `F-builtin-terminal` (M2): the embedded terminal is now a real terminal.
  The `pty` reader builds a `Screen` snapshot — the visible grid with per-cell
  RGB (resolved from the xterm-256 palette), the cursor and a scrolled flag —
  from `alacritty_terminal`'s renderable content. The shell draws it on an
  iced `canvas` (colour cells + cursor), routes raw keyboard to the focused
  PTY (control combos, named keys, cursor sequences, layout text; gated by a
  terminal/search focus model so the search box keeps its own typing),
  propagates window resize to the PTY's cell geometry, and resumes a Claude
  session with `claude --resume <id>` when a session row is clicked. Verified
  end-to-end on Windows: clicking a session resumed a live Claude run inside
  TermHerd, its OSC activity drove the badge, and keystrokes reached it.
- `F-builtin-terminal` (M2, completed): wheel scrollback and drag-to-select
  with copy-to-clipboard close out FR4. The `pty` adapter now runs a reader
  thread (blocking PTY reads) feeding a terminal thread that owns the grid
  and applies bytes / resize / scroll commands, so the viewport reacts to the
  wheel immediately instead of waiting on the next PTY output. Selection is
  tracked in the canvas, highlighted, and copied on release.
- `F-status-notifications` (M2, completed for the current surfaces): the
  `pty` reader thread decodes each raw chunk with `termherd_claude::osc`
  *before* the bytes reach `alacritty_terminal` (which would consume the
  sequences) and folds the markers into a per-session status, emitting
  `PtyEvent::Status` on change. Beyond busy/idle, an OSC 9 notification — a
  permission prompt or an explicit "needs your attention" ping — now maps to
  a distinct `Attention` status; it is sticky against a bare idle prompt (the
  user still has to act) and cleared only when work resumes. The shell feeds
  it to `core` (`Event::StatusChanged`) and surfaces it as a coloured badge on
  the focused terminal *and* as a per-session dot in the sidebar (`core` now
  records which Claude session each terminal resumed, so a browsed row shows
  its live activity). Tab badges arrive with tabs (M3); the bell is decoded
  but deliberately not treated as an activity status.
- `F-builtin-terminal` (M2, in progress): `termherd-pty` adapter — one
  `portable-pty` PTY + `alacritty_terminal` grid per session, owned by its
  own reader thread (actor-per-session, the structural fix for the
  `realSessionId` race, Q6). A `PtyResponder` replies to cursor-position
  queries (`ESC[6n`), without which ConPTY never starts the child on
  Windows. The headless core gained the terminal lifecycle —
  `Event::LaunchSession`/`TerminalInput`/`TerminalResized`/`PtyExited` and
  `Effect::Spawn`/`Write`/`Resize`/`Kill` over a monotonic `SessionId`
  registry — and the iced shell performs those effects against the
  `PtyHost` port: clicking a project opens a terminal, its live screen
  renders as monospace text with a line-input box. Verified end-to-end on
  Windows ConPTY (spawn → reply → write → grid → kill) and visually in the
  shell. Pending: raw key input, colours/cursor/selection, scrollback,
  widget-driven resize.
- Initial scaffold: Cargo workspace (`core` / `claude` / `app`), pinned
  toolchain (1.95.0), MIT license, README, deny config.
- CI: `fmt`, `clippy -D warnings`, `cargo test`, `cargo-deny`, markdownlint
  required on PR (Q2).
- `F-foundations` (M0): workspace skeleton, dependency rule, `tracing` init,
  single-instance lock in `termherd-app`.
- `F-app-shell` (M0): iced 0.14 window shell (OQ1 settled on iced) —
  placeholder view, window bounds persisted to `~/.termherd/window.json`
  on close and restored on launch (FR12); close requests intercepted so
  bounds always save. The menu is deferred to M3: iced has no native menu
  API, and the menu will mirror keymap actions (`F-keyboard-shortcuts`),
  so they land together.
- `F-search` (M1): in-memory search (FR3) — case-insensitive over titles,
  summaries, slugs and indexed text, titles-only toggle; pure
  `filter_projects` in `core` behind `Event::SearchChanged`, search box +
  checkbox in the sidebar.
- `F-session-browser` (M1, completed): debounced `notify` watch on
  `~/.claude/projects` (FR2) — bursts of fs events coalesce into one
  rescan; the sidebar live-updates while Claude CLI writes. Verified
  live: create/delete in the projects tree triggers a ~200 ms rescan.
- `F-session-browser` (M1, first slice): `termherd-scan` adapter — walks
  `~/.claude/projects` with upstream's exact derivation order (direct
  JSONL, then session subdirs and `subagents/`), worktree collapse with
  the fs existence check, underivable folders dropped like upstream but
  logged; `core::browser` — pure grouping (one group per real path, FR1;
  recency ordering) behind `Event::ScanCompleted`; the shell scans off
  the UI thread at startup (FR2, initial scan only) and renders the
  sidebar. Live `notify` updates and FTS search still to come in M1.
- `F-packaging-ci` (M0, unsigned): cargo-dist 0.32 release pipeline —
  tag-triggered GitHub workflow building mac (ARM + x64), Linux
  (x64 + ARM) and Windows artifacts with shell/PowerShell installers and
  checksums. Windows artifact verified locally (10.6 MB binary vs the
  Electron app's ~150 MB). Signing/notarization pending certificates
  (OQ5).
- First TDD targets:
  - `termherd-core::workspace` — pane tree + tabs with unit tests
    (open / split / focus).
  - `termherd-claude::path` — `encode_project_path`, byte-faithful port of
    the JS reference, with unit tests.
  - `termherd-claude::derive` — real-project-path recovery (`extract_cwd`
    from JSONL, worktree collapse), ported from `derive-project-path.js`;
    unit + property tests.
  - `termherd-claude::digest` — session digest (summary, title precedence
    per the #46 contract, message counts, FTS text), ported from
    `read-session-file.js`; deliberately skips corrupt lines instead of
    dropping the whole session (Q5); unit + property tests.
  - `termherd-claude::osc` — PTY status decoding (busy spinner / ✳ idle /
    OSC 9 notifications / alt-screen / bell), ported from the inline
    `main.js` parsing; unit + property tests.
  - Codec validated against a real `~/.claude/projects` tree: every derived
    `cwd` re-encodes to its folder name; all sessions digested.
- `docs/background/` — imported the four 2026-05-27 analysis docs that
  produced the restart decision (assessment, feature sizing, the Electron
  app's architecture and NFRs) plus an index README.
