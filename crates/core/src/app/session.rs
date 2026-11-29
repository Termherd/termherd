//! Session lifecycle: launching, splitting, PTY exit, and the running-process
//! predicates the close/quit confirmations share. Also home to the
//! [`Sessions`] registry — the one owner of the live-session map and the id
//! source.

use std::collections::HashMap;
use std::num::NonZeroU64;
use std::time::SystemTime;

use super::snapshot::{identity_of, proven};
use crate::provider::{ActivitySupport, Provider, ProviderCapabilities};
use crate::snapshot::SessionKind;
use crate::workspace::SplitDir;
use termherd_claude::session_file::SessionFile;

use super::*;

/// Cell size a freshly launched PTY starts at, before the widget reports its
/// real geometry via [`Event::TerminalResized`].
const DEFAULT_COLS: u16 = 80;
const DEFAULT_ROWS: u16 = 24;

/// A terminal session the app is hosting. The PTY handle and terminal grid
/// live in the adapter's task, not here; this is just the lifecycle record.
#[derive(Debug, Clone)]
pub struct LiveSession {
    pub id: SessionId,
    /// The directory the PTY is in, if known: the one it was launched in until
    /// the shell announces otherwise ([`Event::SessionCwdChanged`]), so every
    /// reader sees where the session *is* rather than where it started.
    pub cwd: Option<String>,
    /// The directory the PTY was *launched* in, never rewritten. `cwd` moves
    /// with every `cd`, so after one it is the only remaining trace of the
    /// project a session belongs to — which is the outermost root a path
    /// printed in this terminal could be relative to.
    pub launch_cwd: Option<String>,
    /// What this terminal is running — a shell or a (possibly resumed) Claude
    /// session. The resumed-id lets the sidebar map a browsed session row to its
    /// live activity (FR8); read it via [`Launch::resume_id`].
    pub launch: Launch,
    /// Activity derived from the OSC stream (FR8).
    pub status: SessionStatus,
    /// The job in front of the shell, as the PTY adapter last reported it
    /// ([`Event::ForegroundJobChanged`]). `None` at the prompt and until the
    /// adapter has read it.
    pub foreground: Option<ForegroundJob>,
    /// Claude's session file for the job in front, as the shell last read it
    /// ([`Event::SessionFileRead`]). Only a cache: whether it names this job
    /// is decided on every read, so a stale one names nobody.
    pub session_file: Option<SessionFile>,
    /// The session id the last session file that proved its writer named.
    /// Outlives the Claude that wrote it, so a conversation re-keyed by
    /// `/clear` is still known by its new id once that Claude has exited.
    pub proven_session_id: Option<String>,
    /// When the shell spawned this pane's PTY ([`Event::SessionSpawned`]).
    /// The shell's clock, not core's: core only keeps the stamp.
    pub spawned_at: Option<SystemTime>,
    /// Whether the adapter has ever reported a job in front of this pane's
    /// shell. Until it has, an empty [`Self::foreground`] proves nothing — the
    /// adapter may not have read it yet, or cannot — so only after it does can
    /// an empty one mean the program in front has exited.
    pub foreground_reported: bool,
    /// Whether the adapter has read this pane's foreground process group at
    /// all — set by its first reading, job or none. Never where the adapter
    /// cannot read it, so there [`Self::foreground`] is unknown, not empty.
    pub foreground_known: bool,
    /// Whether the program in this terminal is on the alternate screen
    /// ([`Event::AltScreenChanged`]).
    pub alt_screen: bool,
}

/// The job in front of a session's shell, as the PTY adapter reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForegroundJob {
    /// Its process id, the one a Claude session file is named after.
    pub pid: u32,
    /// When that process started, in the form Claude Code stamps its session
    /// file with (`procStart`). `None` when the adapter could not tell.
    pub started: Option<String>,
}

impl LiveSession {
    /// A session just launched in `cwd`: nothing reported about it yet.
    fn starting(id: SessionId, cwd: Option<String>, launch: Launch) -> Self {
        Self {
            id,
            launch_cwd: cwd.clone(),
            cwd,
            launch,
            status: SessionStatus::Starting,
            foreground: None,
            session_file: None,
            proven_session_id: None,
            spawned_at: None,
            foreground_reported: false,
            foreground_known: false,
            alt_screen: false,
        }
    }

    /// The Claude session id this pane's conversation lives under — the one
    /// accessor every reader of "this pane's transcript" goes through.
    ///
    /// Claude rewrites its session file when `/clear` or a plan-accept re-keys
    /// the conversation, which the launch line cannot follow, so an id a file
    /// proved — kept after its Claude exits — outranks the one the pane was
    /// launched under (minted or resumed). The proof is only as fresh as the
    /// shell's last read of the file.
    #[must_use]
    pub fn claude_session_id(&self) -> Option<&str> {
        self.proven_session_id
            .as_deref()
            .or(self.launch.claude_id())
    }

    /// Record the id the cached session file names, if it proves the job in
    /// front of this pane is the Claude that wrote it. Called whenever either
    /// side of the proof changes.
    fn remember_proven_id(&mut self) {
        let proven = self
            .proven_session_file()
            .and_then(|f| f.session_id.as_deref());
        if let Some(id) = proven
            && self.proven_session_id.as_deref() != Some(id)
        {
            self.proven_session_id = Some(id.to_owned());
        }
    }

    /// The Claude Code version the cached session file states, if it proves
    /// the job in front of this pane is the Claude that wrote it.
    fn live_version(&self) -> Option<&str> {
        self.proven_session_file()?.version.as_deref()
    }

    /// The cached session file, only when it proves the job in front of this
    /// pane is the Claude that wrote it.
    fn proven_session_file(&self) -> Option<&SessionFile> {
        proven(self.foreground.as_ref(), self.session_file.as_ref())
    }

    /// Whether this pane was launched to run Claude — the panes whose name and
    /// colour belong to Claude, and that take a typed slash command. A shell
    /// in which someone started `claude` by hand is not one: the line typed
    /// into it would reach whichever program is in front.
    #[must_use]
    pub fn is_claude_launch(&self) -> bool {
        self.launch.provider() == Some(Provider::Claude)
    }

    /// Whether Claude is still what this pane runs: a Claude launch whose
    /// Claude has not been seen to leave. Once a reported foreground job has
    /// gone, the pane is back at the shell `claude` was typed into, and a line
    /// typed there would run as a command.
    #[must_use]
    pub fn runs_claude(&self) -> bool {
        self.is_claude_launch() && (self.foreground.is_some() || !self.foreground_reported)
    }

    /// Whether this session still holds a **running foreground process** whose
    /// loss is worth confirming before a close. An agent CLI session *is* that
    /// process — the CLI runs in the shell's foreground until it exits, so any
    /// non-exited agent session counts, an idle or unmonitored prompt included.
    /// A plain shell counts while it reports work (`Busy`) or wants the user
    /// (`Attention`), and while a program runs in front of it — which its
    /// status cannot be trusted to say, since a program that is not Claude
    /// and emits no prompt marks leaves it reading idle. Parked at its prompt
    /// there is nothing to lose, so it can be closed silently.
    #[must_use]
    pub fn has_running_process(&self) -> bool {
        match self.status {
            SessionStatus::Exited => false,
            status => match self.launch {
                Launch::Agent { .. } => true,
                Launch::Shell => {
                    matches!(status, SessionStatus::Busy | SessionStatus::Attention)
                        || self.runs_program_in_front()
                }
            },
        }
    }

    /// Whether a program other than the shell has the terminal: a job the
    /// adapter reports in front, or a program on the alternate screen. The
    /// PTY's foreground process group names any job; ConPTY has none, and
    /// there only a Claude is found below the shell, so the alternate screen
    /// is what catches an editor or a pager — not a long `make`.
    fn runs_program_in_front(&self) -> bool {
        self.foreground.is_some() || self.alt_screen
    }
}

/// Per-session activity surfaced in the sidebar and on tabs (FR8).
///
/// Derived in the `pty` adapter from whichever source the terminal offers: a
/// Claude session's own OSC stream (`termherd_claude::osc`), a plain shell's
/// OSC 133 shell-integration marks, or — where neither speaks — the PTY's
/// foreground process group. Providers whose live activity is not yet monitored
/// transition from `Starting` to `Unmonitored` once spawned. `core` only
/// records the verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionStatus {
    /// Spawned; no activity classified yet.
    Starting,
    /// Running a provider whose live activity (`Busy`/`Attention`/`Idle`) is
    /// not monitored; only process exit is tracked.
    Unmonitored,
    /// Work is running: Claude's spinner, or a command the shell reported.
    Busy,
    /// Idle, or waiting at a prompt for input.
    Idle,
    /// Blocked needing the user: a permission prompt or an explicit "needs
    /// your attention" notification (OSC 9). Outranks `Idle` — the user must
    /// act — and is cleared only when work resumes (`Busy`).
    Attention,
    /// The PTY process has exited.
    Exited,
}

impl SessionStatus {
    /// Urgency rank for collapsing several sessions into one indicator — the
    /// sidebar dedupe of duplicate live rows and the per-tab badge (FR8). The
    /// status that most wants the user's eyes wins: `Attention` over `Busy`
    /// over `Idle` over `Unmonitored` over `Starting` over `Exited`.
    #[must_use]
    pub fn urgency(self) -> u8 {
        match self {
            SessionStatus::Attention => 5,
            SessionStatus::Busy => 4,
            SessionStatus::Idle => 3,
            SessionStatus::Unmonitored => 2,
            SessionStatus::Starting => 1,
            SessionStatus::Exited => 0,
        }
    }
}

/// What to run in a launched terminal (FR4a). The core decides the *kind*; the
/// `pty` adapter decides *how* to start it. `Shell` is a bare login shell;
/// `Agent` starts a provider CLI, as its [`AgentLaunch`] says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Launch {
    /// A plain login shell in the working directory.
    Shell,
    /// An agent CLI session, fresh or resumed.
    Agent {
        provider: Provider,
        launch: AgentLaunch,
    },
}

/// How an agent launch starts its conversation or thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentLaunch {
    /// A new conversation. `Some` is the id the shell minted for it when the
    /// provider supports caller-minted ids (e.g. `claude --session-id <id>`),
    /// so its transcript is known before anything is written; `None` leaves the
    /// provider to pick one. `core` never mints one itself: it holds no source
    /// of randomness.
    Fresh(Option<String>),
    /// An existing conversation or thread, resumed by its provider-native id.
    Resume(String),
}

impl Launch {
    /// A fresh session for `provider`, with an optional caller-minted id.
    #[must_use]
    pub fn agent_fresh(provider: Provider, id: Option<String>) -> Self {
        Self::Agent {
            provider,
            launch: AgentLaunch::Fresh(id),
        }
    }

    /// A resumed session for `provider` under its provider-native `id`.
    #[must_use]
    pub fn agent_resume(provider: Provider, id: String) -> Self {
        Self::Agent {
            provider,
            launch: AgentLaunch::Resume(id),
        }
    }

    /// A fresh Claude session, with an optional caller-minted id.
    #[must_use]
    pub fn claude_fresh(id: Option<String>) -> Self {
        Self::agent_fresh(Provider::Claude, id)
    }

    /// A resumed Claude session under `id`.
    #[must_use]
    pub fn claude_resume(id: String) -> Self {
        Self::agent_resume(Provider::Claude, id)
    }

    /// The agent provider this launch runs, or `None` for a plain shell.
    #[must_use]
    pub const fn provider(&self) -> Option<Provider> {
        match self {
            Self::Shell => None,
            Self::Agent { provider, .. } => Some(*provider),
        }
    }

    /// The capability descriptor for this launch's provider, or `None` for a
    /// plain shell.
    #[must_use]
    pub const fn capabilities(&self) -> Option<ProviderCapabilities> {
        match self {
            Self::Shell => None,
            Self::Agent { provider, .. } => Some(provider.capabilities()),
        }
    }

    /// Whether this launch runs a provider whose live activity is not monitored
    /// beyond process exit.
    #[must_use]
    pub const fn is_unmonitored(&self) -> bool {
        matches!(
            self.capabilities(),
            Some(ProviderCapabilities {
                live_activity: ActivitySupport::ProcessOnly,
                ..
            })
        )
    }

    /// The session id this launch resumes, if any — `None` for a shell or a
    /// fresh launch, minted id or not. For Claude, the id a pane's transcript
    /// lives under is [`LiveSession::claude_session_id`].
    #[must_use]
    pub fn resume_id(&self) -> Option<&str> {
        match self {
            Self::Agent {
                launch: AgentLaunch::Resume(id),
                ..
            } => Some(id),
            _ => None,
        }
    }

    /// The Claude session id this launch starts under: the one it resumes, or
    /// the one minted for a fresh conversation. `None` for a shell, a
    /// non-Claude provider, or a fresh launch nobody minted an id for.
    #[must_use]
    pub fn claude_id(&self) -> Option<&str> {
        match self {
            Self::Agent {
                provider: Provider::Claude,
                launch: AgentLaunch::Resume(id) | AgentLaunch::Fresh(Some(id)),
            } => Some(id),
            _ => None,
        }
    }

    /// This launch with a fresh conversation started under an id from `mint`,
    /// called only when the launch is fresh and its provider supports
    /// caller-minted ids (`capabilities().mint_session_id`); a shell, a resume,
    /// or a provider that does not accept minted ids is returned as is. A
    /// minted id names one conversation only: a second session launched under
    /// it would collide with the first one's transcript.
    #[must_use]
    pub fn with_fresh_id(self, mint: impl FnOnce() -> String) -> Self {
        match self {
            Self::Agent {
                provider,
                launch: AgentLaunch::Fresh(_),
            } if provider.capabilities().mint_session_id => Self::Agent {
                provider,
                launch: AgentLaunch::Fresh(Some(mint())),
            },
            other => other,
        }
    }

    /// The program kind this launch runs, without the resume id.
    #[must_use]
    pub fn kind(&self) -> SessionKind {
        match self {
            Self::Shell => SessionKind::Shell,
            Self::Agent { provider, .. } => SessionKind::Agent(*provider),
        }
    }
}

/// What the user asked to open (FR4): a terminal in `cwd`, running some
/// [`Launch`] kind.
#[derive(Debug, Clone)]
pub struct LaunchSpec {
    /// Working directory for the new terminal (the real project path).
    pub cwd: Option<String>,
    /// What to run in the terminal.
    pub launch: Launch,
    /// Tab title to show.
    pub title: String,
    /// Whether the new tab comes to the front.
    pub placement: Placement,
}

/// Where a launched tab lands relative to the user's focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Placement {
    /// Activated, taking focus — what every gesture of the user's own does.
    #[default]
    Foreground,
    /// Appended without being activated, so the focused pane keeps the
    /// keyboard: an agent's worker opened beside a human who is typing.
    Background,
}

/// How a launched Claude session reaches termherd's in-process MCP server: the
/// loopback url and the per-session bearer token. Opaque plain data — `core`
/// carries it from the adapter that mints it (the shell) to the adapter that
/// consumes it (the pty), holding no url/token of its own and doing no I/O.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpConfig {
    /// The loopback MCP server url an `mcpServers` entry points at.
    pub url: String,
    /// The per-session bearer token authorising this session against it.
    pub token: String,
}

/// A spawn request handed to the `pty` adapter. The runtime id is already
/// allocated, so the adapter never invents one.
#[derive(Debug, Clone)]
pub struct SpawnSpec {
    pub session: SessionId,
    pub cwd: Option<String>,
    pub launch: Launch,
    pub cols: u16,
    pub rows: u16,
    /// The live-bridge endpoint to inject as `mcpServers`, for a Claude launch.
    /// `core` always leaves this `None` — it has no server url or token; the
    /// shell adapter fills it in when performing the spawn (it owns the loopback
    /// endpoint and the token registry).
    pub mcp: Option<McpConfig>,
}

/// The live-session registry: the single owner of the map from runtime id to
/// [`LiveSession`] and the monotonic id source. It names the invariant three
/// clusters used to poke a raw `HashMap` for — *a live session is registered
/// here iff a pane hosts it* — so the terminal, tabs and pane clusters all go
/// through one seam. Ids are minted here, single-threaded, before any PTY
/// exists — the structural fix for the `realSessionId` race (Q6).
#[derive(Debug, Default)]
pub struct Sessions {
    map: HashMap<SessionId, LiveSession>,
    /// Monotonic id counter; never reused within a run.
    next_id: u64,
}

impl Sessions {
    /// Mint the next runtime session id. `None` only on u64 overflow (after
    /// ~1.8e19 launches) — surfaced as a silent no-op upstream, never a panic.
    pub(crate) fn allocate(&mut self) -> Option<SessionId> {
        self.next_id = self.next_id.checked_add(1)?;
        NonZeroU64::new(self.next_id).map(SessionId)
    }

    /// Register a live session under its own id.
    pub(crate) fn insert(&mut self, session: LiveSession) {
        self.map.insert(session.id, session);
    }

    /// Drop a session from the registry (its pane has gone).
    pub(crate) fn remove(&mut self, session: &SessionId) -> Option<LiveSession> {
        self.map.remove(session)
    }

    /// The live session for `id`, if registered.
    #[must_use]
    pub fn get(&self, session: &SessionId) -> Option<&LiveSession> {
        self.map.get(session)
    }

    /// Mutable access to the live session for `id`, if registered.
    pub(crate) fn get_mut(&mut self, session: &SessionId) -> Option<&mut LiveSession> {
        self.map.get_mut(session)
    }

    /// Whether `id` is registered (its pane exists), regardless of PTY status.
    #[must_use]
    pub fn contains_key(&self, session: &SessionId) -> bool {
        self.map.contains_key(session)
    }

    /// Every registered live session.
    pub fn values(&self) -> impl Iterator<Item = &LiveSession> {
        self.map.values()
    }

    /// How many sessions are registered.
    #[must_use]
    pub fn len(&self) -> usize {
        self.map.len()
    }

    /// Whether no session is registered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

impl std::ops::Index<&SessionId> for Sessions {
    type Output = LiveSession;

    fn index(&self, session: &SessionId) -> &LiveSession {
        &self.map[session]
    }
}

impl App {
    /// Emit `effect` only while `session` is still live; a stale id (its
    /// terminal already closed) drops the effect, so a late input/resize/scroll
    /// can never act on a dead session.
    pub(super) fn if_live(&self, session: SessionId, effect: Effect) -> Vec<Effect> {
        if self.is_live(session) {
            vec![effect]
        } else {
            Vec::new()
        }
    }

    /// Register a launched session, open it as a tab, and ask the runtime to
    /// spawn its PTY. Returns no effects if id allocation overflows (after
    /// ~1.8e19 launches) — surfaced as a silent no-op, never a panic (Q5).
    pub(super) fn launch(&mut self, spec: LaunchSpec) -> Vec<Effect> {
        let Some(id) = self.sessions.allocate() else {
            return Vec::new();
        };
        let spawn = self.start_session(id, spec.cwd, spec.launch);
        match spec.placement {
            Placement::Foreground => self.workspace.open(id, spec.title),
            Placement::Background => {
                self.workspace.append(id, spec.title);
            }
        }
        self.retitle_tabs();
        vec![spawn]
    }

    /// Register `id` as a session starting `launch` in `cwd`, and the effect
    /// that spawns its PTY. Placing it in the workspace is the caller's.
    pub(super) fn start_session(
        &mut self,
        id: SessionId,
        cwd: Option<String>,
        launch: Launch,
    ) -> Effect {
        self.sessions
            .insert(LiveSession::starting(id, cwd.clone(), launch.clone()));
        Effect::Spawn(SpawnSpec {
            session: id,
            cwd,
            launch,
            cols: DEFAULT_COLS,
            rows: DEFAULT_ROWS,
            mcp: None,
        })
    }

    /// Split the focused pane (FR6): mint a session, inherit the focused pane's
    /// working directory, wrap the leaf into a split, and spawn the new PTY.
    /// Yields no effects on id overflow or if the focus is not on a leaf.
    pub(super) fn split_focused(&mut self, dir: SplitDir) -> Vec<Effect> {
        let Some(id) = self.sessions.allocate() else {
            return Vec::new();
        };
        // Inherit the cwd before the split moves focus to the new pane.
        let cwd = self
            .workspace
            .focused_session()
            .and_then(|focused| self.sessions.get(&focused))
            .and_then(|session| session.cwd.clone());
        if self.workspace.split(dir, id).is_none() {
            return Vec::new();
        }
        vec![self.start_session(id, cwd, Launch::Shell)]
    }

    /// Forget the session whose pane the workspace just closed and kill its
    /// PTY.
    pub(super) fn release_closed_pane(&mut self, id: SessionId) -> Vec<Effect> {
        self.sessions.remove(&id);
        vec![Effect::Kill(id)]
    }

    /// Record `session`'s new activity. An exited session stays exited: a late
    /// report from its dying terminal must not revive it. A session whose
    /// provider has `ActivitySupport::ProcessOnly` stays `Unmonitored` while
    /// alive, so stray shell marks or foreground probes never report fake
    /// busy/idle transitions. A session asking for attention unparks its tab,
    /// without taking the focus.
    pub(super) fn status_changed(
        &mut self,
        session: SessionId,
        status: SessionStatus,
    ) -> Vec<Effect> {
        if let Some(s) = self.sessions.get_mut(&session)
            && s.status != SessionStatus::Exited
        {
            if s.launch.is_unmonitored() && status != SessionStatus::Exited {
                s.status = SessionStatus::Unmonitored;
                return Vec::new();
            }
            s.status = status;
            if status == SessionStatus::Attention
                && let Some(index) = self.workspace.tab_of(session)
            {
                self.workspace.unpark(index);
            }
        }
        Vec::new()
    }

    /// Record the job now in front of `session`'s shell. Unknown sessions are
    /// ignored, like every other adapter report about one.
    pub(super) fn foreground_job_changed(
        &mut self,
        session: SessionId,
        job: Option<ForegroundJob>,
    ) -> Vec<Effect> {
        if let Some(live) = self.sessions.get_mut(&session) {
            live.foreground_known = true;
            live.foreground_reported |= job.is_some();
            live.foreground = job;
            live.remember_proven_id();
        }
        self.retitle_tabs();
        Vec::new()
    }

    /// Record whether `session`'s terminal is on the alternate screen.
    /// Unknown sessions are ignored.
    pub(super) fn alt_screen_changed(&mut self, session: SessionId, on: bool) -> Vec<Effect> {
        if let Some(live) = self.sessions.get_mut(&session) {
            live.alt_screen = on;
        }
        Vec::new()
    }

    /// Cache the session file the shell just read for `session`'s job, or its
    /// absence. Unknown sessions are ignored.
    pub(super) fn session_file_read(
        &mut self,
        session: SessionId,
        file: Option<SessionFile>,
    ) -> Vec<Effect> {
        if let Some(live) = self.sessions.get_mut(&session) {
            live.session_file = file;
            live.remember_proven_id();
        }
        // A re-key moves the pane onto another transcript, and its name with it.
        self.retitle_tabs();
        Vec::new()
    }

    /// The peer name of the Claude in front of `session`, from the cached
    /// session file, by the same proof the snapshot applies.
    #[must_use]
    pub fn peer_name(&self, session: SessionId) -> Option<String> {
        let live = self.sessions.get(&session)?;
        identity_of(live.foreground.as_ref(), live.session_file.as_ref()).peer_name
    }

    /// Stamp `session` with the moment the shell spawned its PTY. Unknown
    /// sessions are ignored. A provider with `ActivitySupport::ProcessOnly`
    /// transitions from `Starting` to `Unmonitored` once spawned.
    pub(super) fn session_spawned(&mut self, session: SessionId, at: SystemTime) -> Vec<Effect> {
        if let Some(live) = self.sessions.get_mut(&session) {
            live.spawned_at = Some(at);
            if live.launch.is_unmonitored() && live.status == SessionStatus::Starting {
                live.status = SessionStatus::Unmonitored;
            }
        }
        Vec::new()
    }

    /// When `session`'s PTY was spawned, while it still runs: `None` for an
    /// unknown or exited session, or one the shell never stamped.
    #[must_use]
    pub fn running_since(&self, session: SessionId) -> Option<SystemTime> {
        let live = self.sessions.get(&session)?;
        if live.status == SessionStatus::Exited {
            return None;
        }
        live.spawned_at
    }

    /// The Claude Code version the Claude in front of `session` reports in its
    /// session file, when the file proves that Claude wrote it.
    #[must_use]
    pub fn live_claude_version(&self, session: SessionId) -> Option<&str> {
        self.sessions.get(&session)?.live_version()
    }

    /// The user typed `bytes` into `session`: written while it lives. Once it
    /// has exited, Enter closes its pane — the pane an unclean exit kept open
    /// (see [`App::pty_exited`]) — and any other key does nothing.
    pub(super) fn terminal_input(&mut self, session: SessionId, bytes: Vec<u8>) -> Vec<Effect> {
        let exited = self
            .sessions
            .get(&session)
            .is_some_and(|s| s.status == SessionStatus::Exited);
        if exited && bytes == b"\r" {
            return self.close_pane_of(session).unwrap_or_default();
        }
        self.if_live(session, Effect::Write { session, bytes })
    }

    /// A session's PTY ended. A *clean* exit — the user typed `exit` at a
    /// prompt — leaves nothing worth reading, so its pane closes on its own;
    /// an unclean exit keeps the dead terminal visible: a failure's last
    /// screen is worth reading. This applies to every launch kind: quitting
    /// Claude never raises this event (`claude` is *typed into* a shell, so
    /// its exit returns to the prompt with the PTY alive and the tab open —
    /// see `launch_command` in the `pty` adapter), which means a clean PTY
    /// exit on a Claude tab is that same shell `exit`, closed like any other.
    /// If launching ever `exec`s Claude directly, revisit: the CLI quitting
    /// would then end the PTY cleanly and auto-close a tab worth reviewing.
    pub(super) fn pty_exited(&mut self, session: SessionId, clean: bool) -> Vec<Effect> {
        if clean
            && self.sessions.contains_key(&session)
            && let Some(effects) = self.close_pane_of(session)
        {
            return effects;
        }
        if let Some(s) = self.sessions.get_mut(&session) {
            s.status = SessionStatus::Exited;
            // The watcher ends with the PTY and never reports the job gone,
            // and a dead job's pid may be reused by another Claude.
            s.foreground = None;
        }
        Vec::new()
    }

    /// Close the pane hosting `session` wherever it lives, without bringing it
    /// into view: the whole tab (snapshotted onto the reopen stack, like a
    /// manual close) when it is the tab's only pane, else just its leaf,
    /// collapsing the split. The one meaning of "close this session's pane",
    /// shared by a clean shell exit and [`Event::ClosePane`]. The emptied
    /// workspace stays open. The `Kill` still goes out for an already-dead
    /// process: it releases the adapter's PTY handles. `None` when no tab
    /// hosts the session.
    pub(super) fn close_pane_of(&mut self, session: SessionId) -> Option<Vec<Effect>> {
        let index = self.workspace.tab_of(session)?;
        let only_pane = self
            .workspace
            .tabs
            .get(index)
            .is_some_and(|tab| tab.sessions() == [session]);
        if only_pane {
            return Some(self.close_tab(index));
        }
        let closed = self.workspace.close_pane_of(session)?;
        Some(self.release_closed_pane(closed))
    }

    /// Whether closing the tab at `index` would kill a running foreground
    /// process, so the GUI must confirm the close first. `false` for a tab
    /// sitting idle (close it silently) and for an unknown index. This single
    /// running-state check is meant to back both the close-tab confirmation and
    /// the quit confirmation, so neither has to re-derive "is a process
    /// running?" for itself.
    #[must_use]
    pub fn tab_has_running_process(&self, index: usize) -> bool {
        self.workspace.tabs.get(index).is_some_and(|tab| {
            tab.sessions().iter().any(|id| {
                self.sessions
                    .get(id)
                    .is_some_and(LiveSession::has_running_process)
            })
        })
    }

    /// Whether any session anywhere still runs a foreground process, so a quit
    /// must confirm before hard-killing them all. The app-wide counterpart to
    /// [`Self::tab_has_running_process`] over the same
    /// [`LiveSession::has_running_process`] predicate, so a close and a quit
    /// never disagree on "is a process running?".
    #[must_use]
    pub fn any_running_process(&self) -> bool {
        self.sessions.values().any(LiveSession::has_running_process)
    }

    /// True if the session exists and its PTY has not exited.
    pub(super) fn is_live(&self, session: SessionId) -> bool {
        self.sessions
            .get(&session)
            .is_some_and(|s| s.status != SessionStatus::Exited)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::testsupport::*;

    #[test]
    fn status_urgency_ranks_attention_highest_and_exited_lowest() {
        use SessionStatus::*;
        let mut ordered = [Exited, Starting, Idle, Busy, Attention];
        ordered.sort_by_key(|s| s.urgency());
        assert_eq!(ordered, [Exited, Starting, Idle, Busy, Attention]);
        assert!(Attention.urgency() > Busy.urgency());
        assert!(Busy.urgency() > Idle.urgency());
        assert!(Idle.urgency() > Starting.urgency());
        assert!(Starting.urgency() > Exited.urgency());
    }

    #[test]
    fn launch_registers_session_opens_tab_and_spawns() {
        let mut app = App::new();
        let effects = app.apply(Event::LaunchSession(LaunchSpec {
            cwd: Some("/proj".into()),
            launch: Launch::Shell,
            title: "proj".into(),
            placement: Placement::Foreground,
        }));

        assert_eq!(app.sessions.len(), 1);
        assert_eq!(app.workspace.tabs.len(), 1);
        let id = app.workspace.focused_session().expect("a focused session");
        assert_eq!(app.sessions[&id].status, SessionStatus::Starting);
        assert_eq!(app.sessions[&id].cwd.as_deref(), Some("/proj"));

        match effects.as_slice() {
            [Effect::Spawn(spec)] => {
                assert_eq!(spec.session, id);
                assert_eq!(spec.cwd.as_deref(), Some("/proj"));
                assert_eq!((spec.cols, spec.rows), (DEFAULT_COLS, DEFAULT_ROWS));
            }
            other => panic!("expected one Spawn, got {other:?}"),
        }
    }

    #[test]
    fn select_on_a_live_session_forwards_the_op_to_its_terminal() {
        let mut app = App::new();
        app.apply(Event::LaunchSession(LaunchSpec {
            cwd: Some("/proj".into()),
            launch: Launch::Shell,
            title: "proj".into(),
            placement: Placement::Foreground,
        }));
        let id = app.workspace.focused_session().expect("a focused session");
        let op = SelectOp::Start {
            line: 2,
            col: 4,
            side: SelectSide::Left,
        };
        match app.apply(Event::Select { session: id, op }).as_slice() {
            [
                Effect::Select {
                    session,
                    op: forwarded,
                },
            ] => {
                assert_eq!(*session, id);
                assert_eq!(*forwarded, op);
            }
            other => panic!("expected one Select effect, got {other:?}"),
        }
    }

    #[test]
    fn a_pointer_reaches_a_live_terminal_and_is_absorbed_for_a_dead_one() {
        use crate::app::{PointerEvent, PointerKind};
        let mut app = App::new();
        app.apply(Event::LaunchSession(LaunchSpec {
            cwd: Some("/proj".into()),
            launch: Launch::Shell,
            title: "proj".into(),
            placement: Placement::Foreground,
        }));
        let id = app.workspace.focused_session().expect("a focused session");
        let pointer = PointerEvent::left(PointerKind::Press, 3, 1);
        match app
            .apply(Event::TerminalPointer {
                session: id,
                pointer,
            })
            .as_slice()
        {
            [
                Effect::TerminalPointer {
                    session,
                    pointer: forwarded,
                },
            ] => {
                assert_eq!(*session, id);
                assert_eq!(*forwarded, pointer);
            }
            other => panic!("expected one TerminalPointer effect, got {other:?}"),
        }
        // A handle nothing owns is absorbed, as every per-session event is.
        let ghost = SessionId(std::num::NonZeroU64::new(999).expect("non-zero"));
        assert!(
            app.apply(Event::TerminalPointer {
                session: ghost,
                pointer,
            })
            .is_empty()
        );
    }

    #[test]
    fn launching_a_resume_records_its_claude_id() {
        let mut app = App::new();
        app.apply(Event::LaunchSession(LaunchSpec {
            cwd: Some("/proj".into()),
            launch: Launch::claude_resume("abc-123".into()),
            title: "proj".into(),
            placement: Placement::Foreground,
        }));
        let id = app.workspace.focused_session().expect("a focused session");
        assert_eq!(app.sessions[&id].launch.resume_id(), Some("abc-123"));
    }

    const MINTED: &str = "0b9f2c4e-7d1a-4e8b-9c3f-5a6d7e8f9012";
    const STARTED: &str = "Wed Oct  7 06:48:07 2026";

    fn launch_spec(launch: Launch) -> LaunchSpec {
        LaunchSpec {
            cwd: Some("/proj".into()),
            launch,
            title: "proj".into(),
            placement: Placement::Foreground,
        }
    }

    fn fresh(id: Option<&str>) -> Launch {
        Launch::claude_fresh(id.map(str::to_owned))
    }

    /// A pane launched as `launch`, told of `job` in front and then of `file`.
    fn pane(
        launch: Launch,
        job: Option<ForegroundJob>,
        file: Option<SessionFile>,
    ) -> (App, SessionId) {
        let mut app = App::new();
        app.apply(Event::LaunchSession(launch_spec(launch)));
        let id = app.workspace.focused_session().expect("a focused session");
        app.apply(Event::ForegroundJobChanged { session: id, job });
        app.apply(Event::SessionFileRead { session: id, file });
        (app, id)
    }

    fn claude_job(pid: u32) -> ForegroundJob {
        ForegroundJob {
            pid,
            started: Some(STARTED.to_owned()),
        }
    }

    fn file_naming(pid: u32, session_id: &str) -> SessionFile {
        SessionFile {
            pid,
            name: None,
            session_id: Some(session_id.to_owned()),
            proc_start: Some(STARTED.to_owned()),
            version: None,
        }
    }

    #[test]
    fn a_launch_names_its_claude_id_whether_minted_or_resumed() {
        assert_eq!(fresh(Some(MINTED)).claude_id(), Some(MINTED));
        assert_eq!(
            fresh(Some(MINTED)).resume_id(),
            None,
            "a minted id is no resume"
        );
        assert_eq!(Launch::claude_resume("abc".into()).claude_id(), Some("abc"));
        assert_eq!(fresh(None).claude_id(), None);
        assert_eq!(Launch::Shell.claude_id(), None);
    }

    #[test]
    fn a_fresh_id_replaces_only_a_fresh_claude_launch() {
        assert_eq!(
            fresh(None).with_fresh_id(|| MINTED.into()),
            fresh(Some(MINTED))
        );
        assert_eq!(
            fresh(Some("old")).with_fresh_id(|| MINTED.into()),
            fresh(Some(MINTED)),
            "a minted id is never launched twice"
        );
        let resume = Launch::claude_resume("abc".into());
        assert_eq!(resume.clone().with_fresh_id(|| MINTED.into()), resume);
        assert_eq!(Launch::Shell.with_fresh_id(|| MINTED.into()), Launch::Shell);
    }

    #[test]
    fn a_fresh_tab_launched_under_a_minted_id_is_known_by_it_at_once() {
        let mut app = App::new();
        app.apply(Event::LaunchSession(launch_spec(fresh(Some(MINTED)))));
        let id = app.workspace.focused_session().expect("a focused session");
        assert_eq!(app.claude_session_id(id), Some(MINTED));
        assert_eq!(app.tab_claude_session_id(0), Some(MINTED));
        assert_eq!(
            app.open_session_for(MINTED),
            Some(id),
            "re-clicking its sidebar row must find the open tab"
        );
    }

    #[test]
    fn a_shell_and_an_unminted_fresh_claude_have_no_session_id() {
        let mut app = App::new();
        app.apply(Event::LaunchSession(launch_spec(Launch::Shell)));
        app.apply(Event::LaunchSession(launch_spec(fresh(None))));
        assert_eq!(app.tab_claude_session_id(0), None);
        assert_eq!(app.tab_claude_session_id(1), None);
        assert_eq!(app.tab_claude_session_id(2), None, "out of range");
    }

    #[test]
    fn the_live_session_file_outranks_the_launch_id_after_a_re_key() {
        let (app, id) = pane(
            fresh(Some(MINTED)),
            Some(claude_job(42)),
            Some(file_naming(42, "re-keyed")),
        );
        assert_eq!(app.claude_session_id(id), Some("re-keyed"));
    }

    #[test]
    fn an_unproven_session_file_never_outranks_the_launch_id() {
        let stale = SessionFile {
            proc_start: Some("another process".into()),
            ..file_naming(42, "stale")
        };
        let (app, id) = pane(fresh(Some(MINTED)), Some(claude_job(42)), Some(stale));
        assert_eq!(app.claude_session_id(id), Some(MINTED));
        let (gone, id) = pane(fresh(Some(MINTED)), None, Some(file_naming(42, "gone")));
        assert_eq!(
            gone.claude_session_id(id),
            Some(MINTED),
            "no job in front, so the cached file proves nothing"
        );
    }

    #[test]
    fn a_re_keyed_id_outlives_the_claude_that_proved_it() {
        let mut app = App::new();
        app.apply(Event::LaunchSession(launch_spec(fresh(Some(MINTED)))));
        let id = app.workspace.focused_session().expect("a focused session");
        app.apply(Event::ForegroundJobChanged {
            session: id,
            job: Some(claude_job(42)),
        });
        app.apply(Event::SessionFileRead {
            session: id,
            file: Some(file_naming(42, "re-keyed")),
        });
        // Claude exits: the prompt is back, and the shell's next read of the
        // file it left behind proves nothing.
        app.apply(Event::ForegroundJobChanged {
            session: id,
            job: None,
        });
        app.apply(Event::SessionFileRead {
            session: id,
            file: None,
        });
        assert_eq!(app.claude_session_id(id), Some("re-keyed"));
    }

    #[test]
    fn a_re_key_retitles_the_tab_after_the_new_conversation() {
        let mut app = App::new();
        let mut renamed = record("re-keyed", "/proj", "after the clear");
        renamed.digest.custom_title = Some("second act".into());
        app.apply(Event::ScanCompleted(vec![renamed]));
        app.apply(Event::LaunchSession(launch_spec(fresh(Some(MINTED)))));
        let id = app.workspace.focused_session().expect("a focused session");
        assert_eq!(app.workspace.tabs[0].title, "proj");

        app.apply(Event::ForegroundJobChanged {
            session: id,
            job: Some(claude_job(42)),
        });
        app.apply(Event::SessionFileRead {
            session: id,
            file: Some(file_naming(42, "re-keyed")),
        });
        assert_eq!(app.workspace.tabs[0].title, "second act");
    }

    #[test]
    fn a_file_proved_only_once_its_job_is_known_is_still_remembered() {
        let mut app = App::new();
        app.apply(Event::LaunchSession(launch_spec(fresh(Some(MINTED)))));
        let id = app.workspace.focused_session().expect("a focused session");
        app.apply(Event::SessionFileRead {
            session: id,
            file: Some(file_naming(42, "re-keyed")),
        });
        app.apply(Event::ForegroundJobChanged {
            session: id,
            job: Some(claude_job(42)),
        });
        app.apply(Event::ForegroundJobChanged {
            session: id,
            job: None,
        });
        assert_eq!(app.claude_session_id(id), Some("re-keyed"));
    }

    #[test]
    fn a_shell_pane_running_claude_by_hand_is_known_by_its_session_file() {
        let (app, id) = pane(
            Launch::Shell,
            Some(claude_job(7)),
            Some(file_naming(7, "typed")),
        );
        assert_eq!(app.claude_session_id(id), Some("typed"));
    }

    proptest::proptest! {
        #[test]
        fn a_proven_file_id_wins_then_the_last_proven_then_the_launch_id(
            launched in proptest::option::of("[a-z]{1,8}"),
            resumed in proptest::bool::ANY,
            file_id in proptest::option::of("[A-Z]{1,8}"),
            job_pid in 1u32..4,
            file_pid in 1u32..4,
            same_start in proptest::bool::ANY,
            last_proven in proptest::option::of("[0-9]{1,8}"),
        ) {
            let launch = match (&launched, resumed) {
                (Some(id), true) => Launch::claude_resume(id.clone()),
                (id, _) => fresh(id.as_deref()),
            };
            let file = SessionFile {
                pid: file_pid,
                name: None,
                session_id: file_id.clone(),
                proc_start: Some(if same_start { STARTED.into() } else { "other".into() }),
                version: None,
            };
            // An earlier Claude in the pane, pid 9, proved `last_proven`.
            let earlier = last_proven.as_deref().map(|id| file_naming(9, id));
            let (mut app, id) = pane(launch, Some(claude_job(9)), earlier);
            app.apply(Event::ForegroundJobChanged { session: id, job: Some(claude_job(job_pid)) });
            app.apply(Event::SessionFileRead { session: id, file: Some(file) });
            let proven = job_pid == file_pid && same_start;
            let expected = file_id
                .as_deref()
                .filter(|_| proven)
                .or(last_proven.as_deref())
                .or(launched.as_deref());
            proptest::prop_assert_eq!(app.claude_session_id(id), expected);
        }
    }

    #[test]
    fn each_launch_gets_a_distinct_id() {
        let mut app = App::new();
        app.apply(Event::LaunchSession(LaunchSpec {
            cwd: None,
            launch: Launch::Shell,
            title: "a".into(),
            placement: Placement::Foreground,
        }));
        app.apply(Event::LaunchSession(LaunchSpec {
            cwd: None,
            launch: Launch::Shell,
            title: "b".into(),
            placement: Placement::Foreground,
        }));
        assert_eq!(app.sessions.len(), 2);
    }

    #[test]
    fn input_and_resize_target_only_live_sessions() {
        let mut app = App::new();
        let spawn = app.apply(Event::LaunchSession(LaunchSpec {
            cwd: None,
            launch: Launch::Shell,
            title: "a".into(),
            placement: Placement::Foreground,
        }));
        let id = match spawn.as_slice() {
            [Effect::Spawn(spec)] | [Effect::Spawn(spec), Effect::TabShown] => spec.session,
            other => panic!("expected Spawn, got {other:?}"),
        };

        let write = app.apply(Event::TerminalInput {
            session: id,
            bytes: b"ls\n".to_vec(),
        });
        assert!(
            matches!(write.as_slice(), [Effect::Write { session, bytes }]
            if *session == id && bytes == b"ls\n")
        );
        let submit = app.apply(Event::TerminalSubmit { session: id });
        assert!(
            matches!(submit.as_slice(), [Effect::Paced { session, writes }] if *session == id && *writes == [b"\r".to_vec()]),
            "{submit:?}"
        );

        let resize = app.apply(Event::TerminalResized {
            session: id,
            cols: 120,
            rows: 40,
        });
        assert!(matches!(
            resize.as_slice(),
            [Effect::Resize { session, cols: 120, rows: 40 }] if *session == id
        ));

        // After exit, no further effects are produced for that session.
        app.apply(Event::PtyExited {
            session: id,
            clean: false,
        });
        assert_eq!(app.sessions[&id].status, SessionStatus::Exited);
        assert!(
            app.apply(Event::TerminalInput {
                session: id,
                bytes: b"x".to_vec(),
            })
            .is_empty()
        );
        // Enter closes the pane the unclean exit kept open.
        app.apply(Event::TerminalInput {
            session: id,
            bytes: b"\r".to_vec(),
        });
        assert_eq!(app.workspace.tab_of(id), None, "Enter closes the dead pane");
        assert!(
            app.apply(Event::TerminalSubmit { session: id }).is_empty(),
            "an exited session is not pressed Enter in"
        );
    }

    #[test]
    fn split_focused_spawns_a_sibling_inheriting_the_cwd() {
        let mut app = App::new();
        app.apply(Event::LaunchSession(LaunchSpec {
            cwd: Some("/proj".into()),
            launch: Launch::Shell,
            title: "proj".into(),
            placement: Placement::Foreground,
        }));
        let effects = app.apply(Event::SplitFocused(SplitDir::Vertical));
        // A new session spawns in the same directory and is focused.
        let new = app.workspace.focused_session().expect("focused pane");
        assert_eq!(app.sessions.len(), 2);
        assert_eq!(app.sessions[&new].cwd.as_deref(), Some("/proj"));
        match effects.as_slice() {
            [Effect::Spawn(spec)] => {
                assert_eq!(spec.session, new);
                assert_eq!(spec.cwd.as_deref(), Some("/proj"));
            }
            other => panic!("expected one Spawn, got {other:?}"),
        }
    }

    #[test]
    fn a_shell_that_announces_a_directory_moves_the_session_into_it() {
        // The launch directory is what the session *started* in; every reader
        // of `cwd` — the MCP snapshot, the capture dump, a split, "new shell
        // here" — asks where it *is*. One field, replaced in place.
        let mut app = App::new();
        app.apply(Event::LaunchSession(LaunchSpec {
            cwd: Some("/proj".into()),
            launch: Launch::Shell,
            title: "proj".into(),
            placement: Placement::Foreground,
        }));
        let id = app.workspace.focused_session().expect("a focused session");
        let effects = app.apply(Event::SessionCwdChanged {
            session: id,
            cwd: "/proj/crates/pty".into(),
        });
        assert_eq!(app.sessions[&id].cwd.as_deref(), Some("/proj/crates/pty"));
        assert!(
            effects.is_empty(),
            "recording where a shell is drives no I/O, got {effects:?}"
        );
    }

    #[test]
    fn a_session_launched_without_a_directory_learns_one_from_its_shell() {
        // A shell opened with no known directory reports `None` to every
        // reader; its own announcement is the only thing that can fill it.
        let mut app = App::new();
        app.apply(Event::LaunchSession(LaunchSpec {
            cwd: None,
            launch: Launch::Shell,
            title: "a".into(),
            placement: Placement::Foreground,
        }));
        let id = app.workspace.focused_session().expect("a focused session");
        app.apply(Event::SessionCwdChanged {
            session: id,
            cwd: "/tmp".into(),
        });
        assert_eq!(app.sessions[&id].cwd.as_deref(), Some("/tmp"));
    }

    #[test]
    fn an_announcement_from_a_session_that_is_gone_changes_nothing() {
        // The PTY thread and the core are not in lockstep: a chunk decoded just
        // before a pane closed still arrives afterwards.
        let mut app = App::new();
        let id = launch(&mut app, "a");
        app.apply(Event::CloseFocusedPane);
        let effects = app.apply(Event::SessionCwdChanged {
            session: id,
            cwd: "/tmp".into(),
        });
        assert!(effects.is_empty());
        assert!(!app.sessions.contains_key(&id));
    }

    #[test]
    fn a_split_inherits_the_directory_the_shell_moved_to() {
        // The inheritance reads `Session.cwd`, so following a `cd` is what
        // makes "split here" land where the user actually is.
        let mut app = App::new();
        app.apply(Event::LaunchSession(LaunchSpec {
            cwd: Some("/proj".into()),
            launch: Launch::Shell,
            title: "proj".into(),
            placement: Placement::Foreground,
        }));
        let id = app.workspace.focused_session().expect("a focused session");
        app.apply(Event::SessionCwdChanged {
            session: id,
            cwd: "/proj/docs".into(),
        });
        let effects = app.apply(Event::SplitFocused(SplitDir::Vertical));
        let new = app.workspace.focused_session().expect("focused pane");
        assert_eq!(app.sessions[&new].cwd.as_deref(), Some("/proj/docs"));
        match effects.as_slice() {
            [Effect::Spawn(spec)] => assert_eq!(spec.cwd.as_deref(), Some("/proj/docs")),
            other => panic!("expected one Spawn, got {other:?}"),
        }
    }

    #[test]
    fn a_cd_moves_the_session_without_renaming_the_tab() {
        // The tab is what the user opened — a project, a session. Following the
        // shell into a subdirectory must not relabel it, or a build that cds
        // around would rewrite the workspace under the user's eyes.
        let mut app = App::new();
        app.apply(Event::LaunchSession(LaunchSpec {
            cwd: Some("/proj".into()),
            launch: Launch::Shell,
            title: "proj".into(),
            placement: Placement::Foreground,
        }));
        let id = app.workspace.focused_session().expect("a focused session");
        app.apply(Event::SessionCwdChanged {
            session: id,
            cwd: "/proj/crates/core".into(),
        });
        assert_eq!(
            app.workspace.tabs[0].display_title(),
            "proj",
            "a `cd` moves the session, not the tab it lives in"
        );
    }

    #[test]
    fn close_focused_pane_kills_only_that_session() {
        let mut app = App::new();
        let first = launch(&mut app, "a");
        app.apply(Event::SplitFocused(SplitDir::Horizontal));
        let split = app.workspace.focused_session().expect("focused pane");

        let effects = app.apply(Event::CloseFocusedPane);
        assert!(matches!(effects.as_slice(), [Effect::Kill(id)] if *id == split));
        assert!(!app.sessions.contains_key(&split));
        // The original session survives and regains focus.
        assert_eq!(app.workspace.focused_session(), Some(first));
        assert!(app.sessions.contains_key(&first));
    }

    #[test]
    fn focus_pane_events_move_the_focused_session() {
        let mut app = App::new();
        let first = launch(&mut app, "a");
        app.apply(Event::SplitFocused(SplitDir::Vertical));
        let second = app.workspace.focused_session().expect("focused pane");
        assert_ne!(first, second);

        app.apply(Event::FocusPrevPane);
        assert_eq!(app.workspace.focused_session(), Some(first));
        app.apply(Event::FocusNextPane);
        assert_eq!(app.workspace.focused_session(), Some(second));
    }

    #[test]
    fn an_idle_plain_shell_tab_has_no_running_process() {
        let mut app = App::new();
        let id = launch(&mut app, "shell");
        // Freshly launched it is `Starting`, then settles to `Idle`; in neither
        // state is there foreground work a close would lose.
        assert!(!app.tab_has_running_process(0));
        app.apply(Event::StatusChanged {
            session: id,
            status: SessionStatus::Idle,
        });
        assert!(!app.tab_has_running_process(0));
    }

    #[test]
    fn a_working_or_blocked_shell_tab_has_a_running_process() {
        for status in [SessionStatus::Busy, SessionStatus::Attention] {
            let mut app = App::new();
            let id = launch(&mut app, "shell");
            app.apply(Event::StatusChanged {
                session: id,
                status,
            });
            assert!(
                app.tab_has_running_process(0),
                "a {status:?} shell has foreground work to lose"
            );
        }
    }

    #[test]
    fn a_claude_tab_has_a_running_process_across_every_live_status() {
        let mut app = App::new();
        let id = launch_claude(&mut app);
        // The `claude` process runs in the shell's foreground until it exits, so
        // every live status counts — an idle prompt included.
        for status in [
            SessionStatus::Starting,
            SessionStatus::Idle,
            SessionStatus::Busy,
            SessionStatus::Attention,
        ] {
            app.apply(Event::StatusChanged {
                session: id,
                status,
            });
            assert!(
                app.tab_has_running_process(0),
                "a live Claude ({status:?}) is a running process"
            );
        }
    }

    /// What the adapter has said about the job in front of a pane's shell.
    #[derive(Debug, Clone, Copy)]
    enum InFront {
        /// A job other than the shell owns the PTY's foreground.
        Job,
        /// The shell itself is in front: it was read, and no job was there.
        Shell,
        /// Never read: the adapter could not say.
        Unknown,
    }

    /// Which kind of pane a row of the table launches.
    #[derive(Debug, Clone, Copy)]
    enum Pane {
        Shell,
        Claude,
    }

    /// Whether a live `pane` in `status`, with `in_front` and the alternate
    /// screen (`alt`) reported for it, holds a process a close must confirm.
    fn running(pane: Pane, status: SessionStatus, in_front: InFront, alt: bool) -> bool {
        let mut app = App::new();
        let session = match pane {
            Pane::Shell => launch(&mut app, "pane"),
            Pane::Claude => launch_claude(&mut app),
        };
        app.apply(Event::StatusChanged { session, status });
        let job = ForegroundJob {
            pid: 4399,
            started: None,
        };
        match in_front {
            InFront::Job => {
                app.apply(Event::ForegroundJobChanged {
                    session,
                    job: Some(job),
                });
            }
            InFront::Shell => {
                app.apply(Event::ForegroundJobChanged { session, job: None });
            }
            InFront::Unknown => {}
        }
        app.apply(Event::AltScreenChanged { session, on: alt });
        let tab = app.tab_has_running_process(0);
        assert_eq!(
            tab,
            app.any_running_process(),
            "a close and a quit read one predicate"
        );
        tab
    }

    #[test]
    fn whether_a_live_session_has_a_running_process_by_every_fact_reported() {
        use InFront::{Job, Shell, Unknown};
        use Pane::Claude;
        use SessionStatus::{Attention, Busy, Idle, Starting};
        // (launch, status, job in front, alt screen) → running.
        let table = [
            // A plain shell parked at its prompt, by every source.
            (Pane::Shell, Idle, Shell, false, false),
            (Pane::Shell, Starting, Shell, false, false),
            (Pane::Shell, Idle, Unknown, false, false),
            // A job in front of the shell runs, whatever the status says: a
            // `make` or `vim` the marks or Claude's titles left reading idle.
            (Pane::Shell, Idle, Job, false, true),
            (Pane::Shell, Starting, Job, false, true),
            (Pane::Shell, Idle, Job, true, true),
            // Where the foreground cannot be read, the alternate screen stands
            // in: a full-screen program is in front.
            (Pane::Shell, Idle, Unknown, true, true),
            (Pane::Shell, Starting, Unknown, true, true),
            // Where it can, the alternate screen still counts: ConPTY's reading
            // names only a Claude, so a `vim` there shows by its screen alone.
            // A crashed program that left it switched on asks once too many.
            (Pane::Shell, Idle, Shell, true, true),
            // The terminal's own account of work still counts on its own.
            (Pane::Shell, Busy, Shell, false, true),
            (Pane::Shell, Attention, Unknown, false, true),
            // A Claude pane is its running process, whatever else is said.
            (Claude, Idle, Shell, false, true),
            (Claude, Idle, Unknown, false, true),
            (Claude, Busy, Job, true, true),
            (Claude, Starting, Unknown, true, true),
        ];
        for (pane, status, in_front, alt, expected) in table {
            assert_eq!(
                running(pane, status, in_front, alt),
                expected,
                "{pane:?} {status:?}, in front: {in_front:?}, alt screen: {alt}"
            );
        }
    }

    #[test]
    fn an_exited_session_has_no_running_process_whatever_was_in_front() {
        let mut app = App::new();
        let session = launch(&mut app, "pane");
        app.apply(Event::ForegroundJobChanged {
            session,
            job: Some(ForegroundJob {
                pid: 4399,
                started: None,
            }),
        });
        app.apply(Event::AltScreenChanged { session, on: true });
        app.apply(Event::PtyExited {
            session,
            clean: false,
        });
        assert!(!app.tab_has_running_process(0));
    }

    #[test]
    fn leaving_the_alternate_screen_ends_the_running_program() {
        let mut app = App::new();
        let session = launch(&mut app, "pane");
        app.apply(Event::AltScreenChanged { session, on: true });
        assert!(app.tab_has_running_process(0));
        app.apply(Event::AltScreenChanged { session, on: false });
        assert!(!app.tab_has_running_process(0));
    }

    #[test]
    fn a_job_leaving_the_front_ends_the_running_program() {
        let mut app = App::new();
        let session = launch(&mut app, "pane");
        app.apply(Event::ForegroundJobChanged {
            session,
            job: Some(ForegroundJob {
                pid: 4399,
                started: None,
            }),
        });
        assert!(app.tab_has_running_process(0));
        app.apply(Event::ForegroundJobChanged { session, job: None });
        assert!(!app.tab_has_running_process(0));
    }

    #[test]
    fn a_clean_shell_exit_closes_its_tab_and_kills_the_pty() {
        let mut app = App::new();
        let keep = launch(&mut app, "keep");
        let done = launch(&mut app, "done");
        let effects = app.apply(Event::PtyExited {
            session: done,
            clean: true,
        });
        // The kill releases the adapter's PTY handles for the dead process.
        assert!(matches!(effects.as_slice(), [Effect::Kill(k), Effect::TabShown] if *k == done));
        assert_eq!(app.workspace.tabs.len(), 1);
        assert!(
            !app.sessions.contains_key(&done),
            "the exited session is forgotten"
        );
        assert!(app.sessions.contains_key(&keep));
    }

    #[test]
    fn a_clean_shell_exit_of_the_last_tab_leaves_the_workspace_open_and_empty() {
        let mut app = App::new();
        let id = launch(&mut app, "only");
        let effects = app.apply(Event::PtyExited {
            session: id,
            clean: true,
        });
        assert!(matches!(effects.as_slice(), [Effect::Kill(k), Effect::TabShown] if *k == id));
        assert!(
            app.workspace.tabs.is_empty(),
            "the tab closes; the app stays"
        );
        assert!(app.sessions.is_empty());
    }

    #[test]
    fn a_clean_shell_exit_in_a_split_collapses_only_its_pane() {
        let mut app = App::new();
        let first = launch(&mut app, "a");
        let second = match app
            .apply(Event::SplitFocused(SplitDir::Vertical))
            .as_slice()
        {
            [Effect::Spawn(spec)] | [Effect::Spawn(spec), Effect::TabShown] => spec.session,
            other => panic!("expected Spawn, got {other:?}"),
        };
        let effects = app.apply(Event::PtyExited {
            session: second,
            clean: true,
        });
        assert!(matches!(effects.as_slice(), [Effect::Kill(k)] if *k == second));
        assert_eq!(
            app.workspace.tabs.len(),
            1,
            "the sibling pane keeps the tab"
        );
        assert_eq!(app.workspace.tabs[0].sessions(), vec![first]);
        assert!(!app.sessions.contains_key(&second));
        assert_eq!(app.workspace.focused_session(), Some(first));
    }

    #[test]
    fn an_auto_closed_tab_lands_on_the_reopen_stack() {
        let mut app = App::new();
        let id = match app
            .apply(Event::LaunchSession(LaunchSpec {
                cwd: Some("/proj".into()),
                launch: Launch::Shell,
                title: "shell".into(),
                placement: Placement::Foreground,
            }))
            .as_slice()
        {
            [Effect::Spawn(spec)] | [Effect::Spawn(spec), Effect::TabShown] => spec.session,
            other => panic!("expected Spawn, got {other:?}"),
        };
        app.apply(Event::PtyExited {
            session: id,
            clean: true,
        });
        // Reopen restores a shell in the directory the exited one ran in.
        match app
            .apply(Event::ReopenClosedTab {
                fresh_claude_id: "minted".into(),
            })
            .as_slice()
        {
            [Effect::Spawn(spec)] => {
                assert_eq!(spec.cwd.as_deref(), Some("/proj"));
                assert_eq!(spec.launch, Launch::Shell);
            }
            other => panic!("expected Spawn, got {other:?}"),
        }
    }

    #[test]
    fn a_dirty_shell_exit_keeps_the_dead_terminal_visible() {
        let mut app = App::new();
        let id = launch(&mut app, "crashed");
        let effects = app.apply(Event::PtyExited {
            session: id,
            clean: false,
        });
        assert!(effects.is_empty());
        assert_eq!(
            app.workspace.tabs.len(),
            1,
            "a failed exit's last screen stays readable"
        );
        assert_eq!(app.sessions[&id].status, SessionStatus::Exited);
    }

    #[test]
    fn a_clean_exit_of_a_claude_tabs_shell_closes_it_too() {
        // Quitting Claude never raises `PtyExited` — the CLI is typed into a
        // shell, so its exit returns to the prompt with the PTY alive (and the
        // tab open for review). A clean PTY exit on a Claude tab is therefore
        // the user typing `exit` at that prompt: close it like any shell.
        let mut app = App::new();
        let id = launch_claude(&mut app);
        let effects = app.apply(Event::PtyExited {
            session: id,
            clean: true,
        });
        assert!(matches!(effects.as_slice(), [Effect::Kill(k), Effect::TabShown] if *k == id));
        assert!(app.workspace.tabs.is_empty());
    }

    #[test]
    fn a_dirty_claude_exit_keeps_the_dead_terminal_visible() {
        let mut app = App::new();
        let id = launch_claude(&mut app);
        let effects = app.apply(Event::PtyExited {
            session: id,
            clean: false,
        });
        assert!(effects.is_empty());
        assert_eq!(app.workspace.tabs.len(), 1);
        assert_eq!(app.sessions[&id].status, SessionStatus::Exited);
    }

    #[test]
    fn an_exited_tab_has_no_running_process() {
        let mut app = App::new();
        let id = launch_claude(&mut app);
        assert!(app.tab_has_running_process(0));
        app.apply(Event::PtyExited {
            session: id,
            clean: false,
        });
        assert!(
            !app.tab_has_running_process(0),
            "nothing is left to kill once the PTY has exited"
        );
    }

    #[test]
    fn a_split_tab_is_running_when_any_pane_is() {
        // Two plain shells split into one tab: idle throughout, the tab closes
        // silently; promote either pane to Busy and the whole tab now hosts
        // running work.
        let mut app = App::new();
        let left = launch(&mut app, "left");
        app.apply(Event::SplitFocused(SplitDir::Vertical));
        assert!(
            !app.tab_has_running_process(0),
            "two idle shells have nothing to lose"
        );
        app.apply(Event::StatusChanged {
            session: left,
            status: SessionStatus::Busy,
        });
        assert!(
            app.tab_has_running_process(0),
            "one busy pane makes the whole tab a running tab"
        );
    }

    #[test]
    fn an_unknown_tab_index_has_no_running_process() {
        let mut app = App::new();
        launch_claude(&mut app);
        assert!(
            !app.tab_has_running_process(9),
            "a stale index must never claim a running process"
        );
    }

    #[test]
    fn any_running_process_spans_every_tab() {
        // The app-wide predicate is true iff some session anywhere is running,
        // regardless of which tab hosts it.
        let mut app = App::new();
        assert!(
            !app.any_running_process(),
            "an empty app has nothing running"
        );

        let idle = launch(&mut app, "idle");
        launch(&mut app, "other"); // a second, unrelated tab
        assert!(
            !app.any_running_process(),
            "two idle plain shells: nothing worth confirming a quit over"
        );

        // Promote the first shell to Busy — now the app as a whole is running,
        // even though it lives in a background tab.
        app.apply(Event::StatusChanged {
            session: idle,
            status: SessionStatus::Busy,
        });
        assert!(
            app.any_running_process(),
            "one busy session anywhere makes the app a running app"
        );
    }

    #[test]
    fn status_changes_are_recorded_but_never_revive_an_exited_session() {
        let mut app = App::new();
        let spawn = app.apply(Event::LaunchSession(LaunchSpec {
            cwd: None,
            launch: Launch::Shell,
            title: "a".into(),
            placement: Placement::Foreground,
        }));
        let id = match spawn.as_slice() {
            [Effect::Spawn(spec)] | [Effect::Spawn(spec), Effect::TabShown] => spec.session,
            other => panic!("expected Spawn, got {other:?}"),
        };

        app.apply(Event::StatusChanged {
            session: id,
            status: SessionStatus::Busy,
        });
        assert_eq!(app.sessions[&id].status, SessionStatus::Busy);

        app.apply(Event::PtyExited {
            session: id,
            clean: false,
        });
        app.apply(Event::StatusChanged {
            session: id,
            status: SessionStatus::Idle,
        });
        assert_eq!(app.sessions[&id].status, SessionStatus::Exited);
    }

    #[test]
    fn a_spawn_stamp_counts_while_the_session_runs_and_not_after() {
        let mut app = App::new();
        let id = launch(&mut app, "sh");
        let at = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000);
        assert_eq!(app.running_since(id), None, "nothing stamped yet");
        assert!(
            app.apply(Event::SessionSpawned { session: id, at })
                .is_empty()
        );
        assert_eq!(app.running_since(id), Some(at));
        app.apply(Event::PtyExited {
            session: id,
            clean: false,
        });
        assert_eq!(app.running_since(id), None, "a dead terminal runs no more");
    }

    /// A fresh Claude pane under `MINTED` whose session file, written by a
    /// process started at `started`, reports Claude Code `version`.
    fn pane_reading(started: &str, version: &str) -> (App, SessionId) {
        let mut app = App::new();
        app.apply(Event::LaunchSession(launch_spec(fresh(Some(MINTED)))));
        let id = app.workspace.focused_session().expect("a focused session");
        app.apply(Event::ForegroundJobChanged {
            session: id,
            job: Some(claude_job(4399)),
        });
        let file = SessionFile {
            proc_start: Some(started.to_owned()),
            version: Some(version.to_owned()),
            ..file_naming(4399, MINTED)
        };
        app.apply(Event::SessionFileRead {
            session: id,
            file: Some(file),
        });
        (app, id)
    }

    #[test]
    fn the_live_version_is_the_one_a_proven_session_file_reports() {
        let (app, id) = pane_reading(STARTED, "2.1.294");
        assert_eq!(app.live_claude_version(id), Some("2.1.294"));
    }

    #[test]
    fn a_session_file_the_job_in_front_did_not_write_reports_no_version() {
        let (app, id) = pane_reading("a later process", "9.9.9");
        assert_eq!(app.live_claude_version(id), None);
    }

    /// Launch a shell at `placement` and return its id.
    fn launch_at(app: &mut App, placement: Placement) -> SessionId {
        match app
            .apply(Event::LaunchSession(LaunchSpec {
                cwd: None,
                launch: Launch::Shell,
                title: "worker".into(),
                placement,
            }))
            .as_slice()
        {
            [Effect::Spawn(spec)] | [Effect::Spawn(spec), Effect::TabShown] => spec.session,
            other => panic!("expected Spawn, got {other:?}"),
        }
    }

    #[test]
    fn a_background_launch_appends_a_tab_and_leaves_focus_where_it_was() {
        let mut app = App::new();
        let first = launch(&mut app, "a");
        launch(&mut app, "b");
        app.apply(Event::ActivateTab(0));
        let worker = launch_at(&mut app, Placement::Background);
        assert_eq!(app.workspace.active, 0, "the active tab stays");
        assert_eq!(app.workspace.focused_session(), Some(first));
        assert_eq!(app.workspace.tab_of(worker), Some(2), "appended last");
        assert!(app.sessions.contains_key(&worker), "registered as live");
    }

    #[test]
    fn a_background_launch_into_an_empty_workspace_is_the_only_tab() {
        // Nothing held focus to keep, so the lone tab is the active one.
        let mut app = App::new();
        let worker = launch_at(&mut app, Placement::Background);
        assert_eq!(app.workspace.focused_session(), Some(worker));
    }

    #[test]
    fn closing_a_pane_by_session_in_an_inactive_tab_keeps_the_active_tab() {
        // The closed tab precedes the active one: the index shifts down, the
        // tab the user is in does not change.
        let mut app = App::new();
        let worker = launch(&mut app, "worker");
        let human = launch(&mut app, "human");
        let effects = app.apply(Event::ClosePane(worker));
        assert!(matches!(effects.as_slice(), [Effect::Kill(id)] if *id == worker));
        assert_eq!(app.workspace.focused_session(), Some(human));
        assert_eq!(app.workspace.tabs.len(), 1);
        assert!(!app.sessions.contains_key(&worker));
    }

    #[test]
    fn closing_an_unfocused_pane_by_session_in_the_active_tab_keeps_focus() {
        let mut app = App::new();
        let left = launch(&mut app, "a");
        app.apply(Event::SplitFocused(SplitDir::Vertical));
        let right = app.workspace.focused_session().expect("the split's pane");
        app.apply(Event::FocusPrevPane);
        assert_eq!(app.workspace.focused_session(), Some(left));
        let effects = app.apply(Event::ClosePane(right));
        assert!(matches!(effects.as_slice(), [Effect::Kill(id)] if *id == right));
        assert_eq!(app.workspace.focused_session(), Some(left));
    }

    #[test]
    fn closing_the_focused_pane_by_session_moves_focus_to_its_sibling() {
        let mut app = App::new();
        let left = launch(&mut app, "a");
        app.apply(Event::SplitFocused(SplitDir::Vertical));
        let right = app.workspace.focused_session().expect("the split's pane");
        app.apply(Event::ClosePane(right));
        assert_eq!(app.workspace.focused_session(), Some(left));
    }

    #[test]
    fn closing_a_lone_pane_by_session_can_be_reopened_like_any_tab_close() {
        let mut app = App::new();
        launch(&mut app, "human");
        let worker = launch_at(&mut app, Placement::Background);
        app.apply(Event::ClosePane(worker));
        let reopened = app.apply(Event::ReopenClosedTab {
            fresh_claude_id: "minted".into(),
        });
        assert!(
            matches!(reopened.as_slice(), [Effect::Spawn(_), Effect::TabShown]),
            "the closed tab is on the reopen stack, got {reopened:?}"
        );
    }

    #[test]
    fn closing_a_pane_by_an_unknown_session_does_nothing() {
        let mut app = App::new();
        let only = launch(&mut app, "a");
        assert!(app.apply(Event::ClosePane(sid(99))).is_empty());
        assert_eq!(app.workspace.focused_session(), Some(only));
    }

    /// One step of the background property: a foreground launch or tab switch
    /// to move focus around, or a background launch or close to test.
    #[derive(Debug, Clone)]
    enum Step {
        Foreground,
        Activate(usize),
        Split,
        Background,
        Close(usize),
    }

    fn step() -> impl proptest::strategy::Strategy<Value = Step> {
        use proptest::prelude::*;
        prop_oneof![
            Just(Step::Foreground),
            (0..8usize).prop_map(Step::Activate),
            Just(Step::Split),
            Just(Step::Background),
            (0..16usize).prop_map(Step::Close),
        ]
    }

    proptest::proptest! {
        #[test]
        fn a_background_open_or_close_never_moves_focus_off_a_pane_it_kept(
            steps in proptest::collection::vec(step(), 1..40),
        ) {
            let mut app = App::new();
            for step in steps {
                let before = app.workspace.focused_session();
                match step {
                    Step::Foreground => {
                        launch_at(&mut app, Placement::Foreground);
                    }
                    Step::Activate(index) => {
                        app.apply(Event::ActivateTab(index));
                    }
                    Step::Split => {
                        app.apply(Event::SplitFocused(SplitDir::Vertical));
                    }
                    Step::Background => {
                        let opened = launch_at(&mut app, Placement::Background);
                        let after = app.workspace.focused_session();
                        proptest::prop_assert_eq!(after, before.or(Some(opened)));
                    }
                    Step::Close(pick) => {
                        let mut live: Vec<SessionId> = app.sessions.values().map(|s| s.id).collect();
                        live.sort_by_key(|id| id.0);
                        let Some(target) = live.get(pick % live.len().max(1)).copied() else {
                            continue;
                        };
                        app.apply(Event::ClosePane(target));
                        if before != Some(target) {
                            proptest::prop_assert_eq!(app.workspace.focused_session(), before);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn with_fresh_id_only_mints_for_providers_that_support_minted_ids() {
        for provider in [Provider::Codex, Provider::Antigravity] {
            let fresh = Launch::agent_fresh(provider, None);
            assert_eq!(
                fresh
                    .clone()
                    .with_fresh_id(|| panic!("must not mint for {provider:?}")),
                fresh
            );
            let resumed = Launch::agent_resume(provider, "thread-1".into());
            assert_eq!(resumed.resume_id(), Some("thread-1"));
            assert_eq!(resumed.claude_id(), None);
            assert_eq!(resumed.kind(), SessionKind::Agent(provider));
        }
    }

    #[test]
    fn unmonitored_provider_transitions_to_unmonitored_on_spawn_and_ignores_fake_activity() {
        for provider in [Provider::Codex, Provider::Antigravity] {
            let mut app = App::new();
            let effects = app.apply(Event::LaunchSession(LaunchSpec {
                cwd: Some("/repo".into()),
                launch: Launch::agent_fresh(provider, None),
                title: "repo".into(),
                placement: Placement::Foreground,
            }));
            let Effect::Spawn(spec) = &effects[0] else {
                panic!("expected Spawn");
            };
            let id = spec.session;
            assert_eq!(app.sessions[&id].status, SessionStatus::Starting);
            assert!(app.sessions[&id].has_running_process());

            app.apply(Event::SessionSpawned {
                session: id,
                at: SystemTime::UNIX_EPOCH,
            });
            assert_eq!(app.sessions[&id].status, SessionStatus::Unmonitored);
            assert!(app.sessions[&id].has_running_process());

            app.apply(Event::StatusChanged {
                session: id,
                status: SessionStatus::Idle,
            });
            assert_eq!(app.sessions[&id].status, SessionStatus::Unmonitored);

            app.apply(Event::PtyExited {
                session: id,
                clean: false,
            });
            assert_eq!(app.sessions[&id].status, SessionStatus::Exited);
            assert!(!app.sessions[&id].has_running_process());
        }
    }
}
