//! The per-session actor: the terminal thread that owns the `alacritty_terminal`
//! grid, the reader thread that feeds it PTY bytes, and the waiter thread that
//! reaps the process. There is no shared `&mut Session` — the control half here
//! only writes to the PTY and sends [`TermCmd`]s; the grid lives on its thread
//! (Q6). Also home to [`PtyResponder`], which answers the cursor-position and
//! colour queries the parser raises.

use std::io::{Read, Write};
use std::sync::{Arc, Mutex, PoisonError, RwLock, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use alacritty_terminal::Term;
use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::Scroll;
use alacritty_terminal::term::Config;
use alacritty_terminal::term::test::TermSize;
use alacritty_terminal::vte::ansi::{NamedColor, Processor, Rgb};
use portable_pty::{Child, ChildKiller, MasterPty};
use termherd_claude::osc::{OscSignal, decode_chunk};

use termherd_core::workspace::SessionId;
use termherd_core::{
    ForegroundJob, PointerEvent, PointerRoute, ScrollTarget, SelectOp, SessionStatus,
};

use crate::events::{EventSink, PtyEvent};
use crate::grid::{Palette, apply_pointer, apply_select, indexed_rgb, selection_text, snapshot};
use crate::input::{mouse_bytes, wheel_bytes};
use crate::mode::{self, mouse_reporting};
use crate::prompt::decode_marks;
use crate::status::{Activity, foreground_leader, foreground_status, job_in_front, process_start};
use crate::workdir::decode_cwd;

/// Read buffer for the per-session reader thread.
const READ_BUF: usize = 8192;

/// How long the terminal thread keeps draining trailing output after the
/// waiter reported the process exit, before declaring the session over.
const EOF_DRAIN_QUIET: std::time::Duration = std::time::Duration::from_millis(50);

/// Shortest gap between two emitted screens. Each copies the whole grid, and
/// one per read chunk queues them faster than the GUI drains them.
pub(crate) const SCREEN_INTERVAL: Duration = Duration::from_millis(8);

/// Paces the screens the terminal thread publishes: the first change goes out
/// at once, then at most one per interval, and the last always once the gap
/// passes.
struct ScreenPacer {
    interval: Duration,
    last_sent: Option<Instant>,
    unsent: bool,
}

impl ScreenPacer {
    fn new(interval: Duration) -> Self {
        Self {
            interval,
            last_sent: None,
            unsent: false,
        }
    }

    /// When the change held back goes out, if one is held.
    fn due(&self) -> Option<Instant> {
        self.last_sent
            .filter(|_| self.unsent)
            .map(|at| at + self.interval)
    }

    /// The grid changed: publish it now unless one went out too recently.
    fn changed(&mut self, now: Instant, publish: impl FnOnce()) {
        self.unsent = true;
        if self
            .last_sent
            .is_none_or(|at| now.saturating_duration_since(at) >= self.interval)
        {
            self.publish(now, publish);
        }
    }

    /// Publish the change held back, if its time has come.
    fn publish_due(&mut self, now: Instant, publish: impl FnOnce()) {
        if self.due().is_some_and(|at| at <= now) {
            self.publish(now, publish);
        }
    }

    /// Publish the change held back now, whatever the pacing.
    fn publish_held(&mut self, now: Instant, publish: impl FnOnce()) {
        if self.unsent {
            self.publish(now, publish);
        }
    }

    fn publish(&mut self, now: Instant, publish: impl FnOnce()) {
        publish();
        self.last_sent = Some(now);
        self.unsent = false;
    }
}

/// The PTY's input side, shared between user writes (the manager) and terminal
/// replies (the parser). A `Mutex` serialises the two so responses never
/// interleave with keystrokes mid-sequence.
pub(crate) type SharedWriter = Arc<Mutex<Box<dyn Write + Send>>>;

/// The PTY's control side, shared between the manager (resize) and the watcher
/// thread (reading the foreground process group). Neither holds it for long.
pub(crate) type SharedMaster = Arc<Mutex<Box<dyn MasterPty + Send>>>;

/// The palette every session renders with, shared between the manager and
/// each terminal thread so a scheme change reaches running sessions without a
/// respawn.
pub(crate) type SharedPalette = Arc<RwLock<Palette>>;

/// The palette in force right now. A poisoned lock still holds a whole
/// palette — a writer cannot half-assign one — so its value is read anyway.
fn current(palette: &SharedPalette) -> Palette {
    palette
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

/// How often the watcher thread asks the PTY which process group owns it. Short
/// enough that `wait_for_status` on an unintegrated shell settles promptly,
/// long enough to be free: one `tcgetpgrp` per session per tick.
///
/// Slower on Windows, where a tick lists every process on the machine (a few
/// milliseconds each) and drives no status, only the job in front, which
/// changes when a program starts or exits.
///
/// shortcut: one listing per pane per tick; a listing shared by every pane
/// would cut it to one per tick, if many panes ever make it show.
const FOREGROUND_POLL: std::time::Duration = if cfg!(windows) {
    std::time::Duration::from_secs(1)
} else {
    std::time::Duration::from_millis(250)
};

/// Answers terminal queries the parser raises — chiefly the cursor-position
/// report (`ESC[6n`). **ConPTY blocks startup until it gets that reply**, so
/// dropping it (as `VoidListener` would) hangs every Windows session; this is
/// also what lets programs query the terminal on every platform.
///
/// Colour queries (OSC 4/10/11/12) are answered from the session's palette:
/// a CLI's theme auto-detection asks for the background (OSC 11) and picks
/// light or dark from the reply — unanswered, it assumes dark.
#[derive(Clone)]
struct PtyResponder {
    writer: SharedWriter,
    palette: SharedPalette,
}

impl EventListener for PtyResponder {
    fn send_event(&self, event: Event) {
        let reply = match event {
            Event::PtyWrite(text) => text,
            Event::ColorRequest(index, format) => match query_rgb(index, &current(&self.palette)) {
                Some([r, g, b]) => format(Rgb { r, g, b }),
                None => return,
            },
            _ => return,
        };
        if let Ok(mut w) = self.writer.lock() {
            let _ = w.write_all(reply.as_bytes());
            let _ = w.flush();
        }
    }
}

/// The palette colour a query index refers to: 0–255 the indexed palette,
/// then the named foreground/background/cursor. The dim variants beyond have
/// no query sequence, so they draw no reply.
fn query_rgb(index: usize, palette: &Palette) -> Option<[u8; 3]> {
    match index {
        0..=255 => Some(indexed_rgb(index as u8, palette)),
        i if i == NamedColor::Foreground as usize => Some(palette.foreground),
        i if i == NamedColor::Background as usize => Some(palette.background),
        i if i == NamedColor::Cursor as usize => Some(palette.cursor),
        _ => None,
    }
}

/// A command for the per-session terminal thread, which owns the grid.
pub(crate) enum TermCmd {
    /// Raw bytes read from the PTY.
    Bytes(Vec<u8>),
    /// Resize the grid (the PTY itself is resized by the manager).
    Resize(u16, u16),
    /// Move the viewport: a relative line delta or an absolute top/bottom jump.
    Scroll(ScrollTarget),
    /// Change the grid-anchored text selection (press / drag / clear).
    Select(SelectOp),
    /// A cell-addressed pointer event, placed with the live scroll offset.
    Pointer(PointerEvent),
    /// Copy the current selection to the clipboard via a `SelectionCopied` event.
    CopySelection,
    /// One reading of the PTY's foreground process group. `status` is what it
    /// implies about the session's activity — the stand-in source for a shell
    /// whose integration did not take (see [`crate::status`]) — and `job` the
    /// job in front of the shell, `Some(None)` while the shell itself is.
    /// Each is `None` when the platform cannot say, and apart: ConPTY reads
    /// the job off the process tree but has no status to give.
    Foreground {
        status: Option<SessionStatus>,
        job: Option<Option<ForegroundJob>>,
    },
    /// The shared palette changed: emit a fresh screen in the new colours.
    Repaint,
    /// The PTY reached end of file; the process is gone. `clean` carries the
    /// reaped exit status (see [`PtyEvent::Exited`]), `code` its exit code
    /// when the process could be reaped.
    Eof { clean: bool, code: Option<u32> },
}

/// The control-side handle to one session. The grid lives in the terminal
/// thread; this half writes to the PTY, drives resize/scroll and kills.
pub(crate) struct Session {
    pub(crate) master: SharedMaster,
    pub(crate) writer: SharedWriter,
    pub(crate) killer: Box<dyn ChildKiller + Send + Sync>,
    /// Commands to the terminal thread (resize / scroll). The reader thread
    /// holds a clone for `Bytes`, the waiter thread one for `Eof`.
    pub(crate) ctrl: mpsc::Sender<TermCmd>,
    pub(crate) reader: Option<JoinHandle<()>>,
    pub(crate) term: Option<JoinHandle<()>>,
}

/// The PTY reader thread: blocking-reads bytes and forwards them to the
/// terminal thread. Reading is isolated here so the terminal thread can react
/// to resize/scroll immediately, without waiting on a blocked `read` (FR4
/// scrollback). End-of-session is *not* detected here: under ConPTY the output
/// pipe only closes when the pseudo console itself is dropped, so a child's
/// natural exit never surfaces as EOF — the waiter thread owns that signal.
pub(crate) fn spawn_reader(
    session: SessionId,
    mut reader: Box<dyn Read + Send>,
    ctrl: mpsc::Sender<TermCmd>,
) -> JoinHandle<()> {
    std::thread::Builder::new()
        .name(format!("pty-rd-{}", session.0.get()))
        .spawn(move || {
            let mut buf = [0u8; READ_BUF];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        if ctrl.send(TermCmd::Bytes(buf[..n].to_vec())).is_err() {
                            break;
                        }
                    }
                    Err(e) => {
                        tracing::debug!(%e, session = session.0.get(), "pty reader stopped");
                        break;
                    }
                }
            }
        })
        .unwrap_or_else(|error| {
            tracing::warn!(
                %error,
                session = session.0.get(),
                "could not spawn the pty reader thread"
            );
            std::thread::spawn(|| {})
        })
}

/// The child-waiter thread: blocks until the session's process exits, reaps it
/// (no zombie), and tells the terminal thread the session is over — with
/// whether it completed successfully, which drives the auto-close on a clean
/// shell exit. Exit must be observed on the process itself, not as reader EOF
/// (see [`spawn_reader`]).
pub(crate) fn spawn_waiter(
    session: SessionId,
    mut child: Box<dyn Child + Send + Sync>,
    ctrl: mpsc::Sender<TermCmd>,
    sink: EventSink,
) -> JoinHandle<()> {
    std::thread::Builder::new()
        .name(format!("pty-wt-{}", session.0.get()))
        .spawn(move || {
            let status = child.wait().ok();
            let _ = ctrl.send(TermCmd::Eof {
                clean: status
                    .as_ref()
                    .is_some_and(portable_pty::ExitStatus::success),
                code: status.map(|status| status.exit_code()),
            });
        })
        .unwrap_or_else(|_| {
            // Without a waiter the exit would never be observed; declare the
            // session over rather than leaving it undead.
            sink(PtyEvent::Exited {
                session,
                clean: false,
            });
            std::thread::spawn(|| {})
        })
}

/// The line written under a session's last output when its process exits
/// uncleanly, since its pane stays open (`core` closes it on the next Enter).
fn exit_banner(code: Option<u32>) -> String {
    let status = code.map_or_else(
        || "process exited".to_owned(),
        |code| format!("process exited with code {code}"),
    );
    format!("\r\n\x1b[0;2m[{status}. Press Enter to close]\x1b[0m")
}

/// Record what a chunk reported for a value the terminal keeps announcing —
/// its directory, its title — and hand it back **only when it is news**,
/// updating `seen` as it goes. `None` in means the chunk said nothing, which is
/// not the same as saying the same thing again, and neither is worth an event.
///
/// One function for both, because both hold the same rule: the announcement
/// rides every prompt, so most repeat the last one, and forwarding those would
/// wake the whole update loop to change nothing. Stated twice it would drift on
/// the first edit that touched one of them.
fn news<T: PartialEq + Clone>(seen: &mut Option<T>, reported: Option<T>) -> Option<T> {
    let reported = reported?;
    if seen.as_ref() == Some(&reported) {
        return None;
    }
    *seen = Some(reported.clone());
    Some(reported)
}

/// What the terminal did with a cell-addressed pointer event.
#[derive(Debug, PartialEq, Eq)]
enum PointerInput {
    /// The child reads the mouse: the bytes to write it.
    Forward(Vec<u8>),
    /// The terminal's own selection moved, so the screen must be re-emitted.
    Selected,
    /// A motion the child's mode does not cover, dropped — under any mouse
    /// reporting the mouse is the child's.
    Dropped,
}

/// Decide a pointer event on the terminal's *live* mode — a caller's snapshot
/// may lag it — and apply the local half.
fn pointer_input<T: EventListener>(term: &mut Term<T>, pointer: PointerEvent) -> PointerInput {
    let mode = *term.mode();
    match pointer.route(mouse_reporting(mode)) {
        PointerRoute::Forward => PointerInput::Forward(mouse_bytes(mode, pointer)),
        PointerRoute::Select => {
            apply_pointer(term, pointer);
            PointerInput::Selected
        }
        PointerRoute::Nothing => PointerInput::Dropped,
    }
}

/// Write an encoded mouse report to the child. A failed write is logged, not
/// surfaced: the pointer has no reply channel, and a child that has gone away
/// is reported by the reader thread, not by its last missed click.
fn forward_mouse(session: SessionId, input: &SharedWriter, bytes: &[u8]) {
    if let Ok(mut w) = input.lock()
        && let Err(error) = w.write_all(bytes).and_then(|()| w.flush())
    {
        tracing::debug!(session = session.0.get(), %error, "mouse forward to PTY failed");
    }
}

/// Emit a [`PtyEvent::Status`] when `activity` has moved off `before`. Both
/// sources — the OSC fold and the foreground poll — report through here, so a
/// status change is logged and published in exactly one place.
///
/// `publish_screen` runs first, and only on a change: a reader that sees the
/// status must find at least the screen of the bytes that produced it.
fn report_status(
    session: SessionId,
    before: SessionStatus,
    activity: &Activity,
    sink: &EventSink,
    publish_screen: impl FnOnce(),
) {
    if activity.status == before {
        return;
    }
    publish_screen();
    tracing::debug!(
        session = session.0.get(),
        from = ?before,
        to = ?activity.status,
        "session status changed"
    );
    sink(PtyEvent::Status {
        session,
        status: activity.status,
    });
}

/// The foreground-watcher thread: reports which process group owns the PTY, so
/// a shell whose integration did not take is not left mute (see
/// [`crate::status::Activity`]), and which job runs in front of the shell —
/// under ConPTY, read off the process tree below it
/// ([`crate::status::job_in_front`]). It stops as soon as the terminal thread is
/// gone — the send fails — so it never outlives its session.
///
/// A thread rather than a timer on the runtime: the read is a blocking `ioctl`
/// through `portable_pty`, and the terminal thread must stay free to drain
/// output. `shell` is the session's own process id, the thing a foreground
/// reading is compared against.
pub(crate) fn spawn_watcher(
    session: SessionId,
    master: SharedMaster,
    shell: Option<u32>,
    ctrl: mpsc::Sender<TermCmd>,
) -> JoinHandle<()> {
    std::thread::Builder::new()
        .name(format!("pty-fg-{}", session.0.get()))
        .spawn(move || {
            let mut job: Option<ForegroundJob> = None;
            loop {
                std::thread::sleep(FOREGROUND_POLL);
                let leader = match master.lock() {
                    Ok(master) => foreground_leader(master.as_ref()),
                    // A poisoned lock means the manager panicked mid-resize;
                    // the stand-in is optional, so end quietly.
                    Err(_) => break,
                };
                let read = job_in_front(leader, shell);
                // A reading that failed changes nothing: the job and its
                // stamp stand until one succeeds.
                if let Some(pid) = read {
                    job = next_job(job, pid, process_start);
                }
                let reading = TermCmd::Foreground {
                    status: foreground_status(leader, shell),
                    job: read.map(|_| job.clone()),
                };
                if ctrl.send(reading).is_err() {
                    break;
                }
            }
        })
        .unwrap_or_else(|error| {
            // Losing the stand-in costs an unintegrated shell its status, not
            // the session — say so and carry on.
            tracing::warn!(
                %error,
                session = session.0.get(),
                "could not spawn the foreground watcher thread"
            );
            std::thread::spawn(|| {})
        })
}

/// The job now in front, given the one before it. Its start is looked up
/// (`process_start`) once per new job rather than on every poll, and again
/// while a stamp is missing, since a lookup can lose the race with a process
/// that is only just starting.
fn next_job(
    before: Option<ForegroundJob>,
    pid: Option<u32>,
    start_of: impl FnOnce(u32) -> Option<String>,
) -> Option<ForegroundJob> {
    let pid = pid?;
    match before {
        Some(job) if job.pid == pid && job.started.is_some() => Some(job),
        _ => Some(ForegroundJob {
            pid,
            started: start_of(pid),
        }),
    }
}

/// What the terminal thread wakes up to.
enum Next {
    Cmd(TermCmd),
    /// The deadline passed with no command.
    Due,
    /// Every command sender is gone.
    Closed,
}

/// Block for the next command, or until `deadline` when there is one.
fn next_cmd(rx: &mpsc::Receiver<TermCmd>, deadline: Option<Instant>) -> Next {
    let Some(at) = deadline else {
        return rx.recv().map_or(Next::Closed, Next::Cmd);
    };
    match rx.recv_timeout(at.saturating_duration_since(Instant::now())) {
        Ok(cmd) => Next::Cmd(cmd),
        Err(mpsc::RecvTimeoutError::Timeout) => Next::Due,
        Err(mpsc::RecvTimeoutError::Disconnected) => Next::Closed,
    }
}

/// The terminal thread: owns the `alacritty_terminal` grid and applies every
/// [`TermCmd`] (bytes → parse + status, resize, scroll), emitting a `Screen`
/// at most every `screen_interval` ([`SCREEN_INTERVAL`] outside tests). It
/// exits — and reports [`PtyEvent::Exited`] — when the reader signals EOF or
/// every command sender is dropped.
pub(crate) fn spawn_term(
    session: SessionId,
    ctrl_rx: mpsc::Receiver<TermCmd>,
    size: (u16, u16),
    writer: SharedWriter,
    sink: EventSink,
    palette: SharedPalette,
    screen_interval: Duration,
) -> JoinHandle<()> {
    let (cols, rows) = size;
    let term_sink = sink.clone();
    std::thread::Builder::new()
        .name(format!("pty-tm-{}", session.0.get()))
        .spawn(move || {
            // The responder writes cursor-report replies; the loop keeps its own
            // handle to forward wheel input to mouse-mode apps.
            let input = writer.clone();
            let mut term = Term::new(
                Config::default(),
                &TermSize::new(cols as usize, rows as usize),
                PtyResponder {
                    writer,
                    palette: palette.clone(),
                },
            );
            let mut parser: Processor = Processor::new();
            let mut activity = Activity::starting();
            let mut title: Option<String> = None;
            let mut cwd: Option<String> = None;
            // `None` until the first reading the platform could make, so that
            // one goes out even with the shell in front.
            let mut in_front: Option<Option<ForegroundJob>> = None;
            let mut alt_screen = Some(false);
            // Stays false when the loop ends without an EOF (every sender
            // dropped) — an unobserved exit is never a clean one.
            let mut clean = false;
            let mut pacer = ScreenPacer::new(screen_interval);
            let screen = |term: &Term<PtyResponder>| PtyEvent::Output {
                session,
                screen: snapshot(term, &current(&palette)),
            };
            loop {
                let deadline = [pacer.due(), activity.due()].into_iter().flatten().min();
                let next = next_cmd(&ctrl_rx, deadline);
                // A queued command never lets the deadline fire, so a held idle
                // that has stood is published before whatever comes next.
                let (before, now) = (activity.status, Instant::now());
                if activity.settle(now) {
                    report_status(session, before, &activity, &term_sink, || {
                        pacer.publish_held(now, || term_sink(screen(&term)));
                    });
                }
                let cmd = match next {
                    Next::Cmd(cmd) => cmd,
                    Next::Due => {
                        pacer.publish_due(now, || term_sink(screen(&term)));
                        continue;
                    }
                    Next::Closed => break,
                };
                // A chunk's status goes out once the chunk is drawn, below.
                let mut status_from = None;
                match cmd {
                    TermCmd::Bytes(bytes) => {
                        // OSC status comes from the raw bytes — alacritty
                        // consumes the sequences, so decode before parsing.
                        let text = String::from_utf8_lossy(&bytes);
                        let signals = decode_chunk(&text);
                        let marks = decode_marks(&text);
                        status_from = Some(activity.status);
                        activity.observe(&signals, &marks, Instant::now());
                        // Forward each OSC 9 notification's text to the OS,
                        // independent of the status fold above — the in-app
                        // `Attention` badge and the desktop alert are two
                        // surfaces of the same ping.
                        for signal in &signals {
                            if let OscSignal::Notification(body) = signal {
                                term_sink(PtyEvent::Notification {
                                    session,
                                    body: body.clone(),
                                });
                            }
                        }
                        // Follow the shell into whatever directory it reports.
                        if let Some(cwd) = news(&mut cwd, decode_cwd(&text)) {
                            term_sink(PtyEvent::Cwd { session, cwd });
                        }
                        // Follow Claude's reported title; the last title in the
                        // chunk wins.
                        let reported = signals.iter().rev().find_map(|s| match s {
                            OscSignal::Title(t) => Some(t.clone()),
                            _ => None,
                        });
                        if let Some(title) = news(&mut title, reported) {
                            term_sink(PtyEvent::Title { session, title });
                        }
                        parser.advance(&mut term, &bytes);
                        let on = Some(mode::alt_screen(*term.mode()));
                        if let Some(on) = news(&mut alt_screen, on) {
                            term_sink(PtyEvent::AltScreen { session, on });
                        }
                    }
                    TermCmd::Resize(c, r) => {
                        term.resize(TermSize::new(c as usize, r as usize));
                    }
                    TermCmd::Scroll(target) => {
                        // A wheel turn over a mouse-mode / alt-scroll app is
                        // forwarded as input bytes; otherwise (and for the
                        // absolute jumps) it moves our own scrollback.
                        match target {
                            ScrollTarget::Wheel { col, row, lines } => {
                                match wheel_bytes(*term.mode(), col, row, lines) {
                                    Some(bytes) => forward_mouse(session, &input, &bytes),
                                    None => term.scroll_display(Scroll::Delta(lines)),
                                }
                            }
                            ScrollTarget::Top => term.scroll_display(Scroll::Top),
                            ScrollTarget::Bottom => term.scroll_display(Scroll::Bottom),
                        }
                    }
                    TermCmd::Select(op) => apply_select(&mut term, op),
                    // Only a local selection changes a pixel; a forwarded or
                    // dropped event must not re-emit the screen, since under
                    // motion reporting one arrives per pixel the pointer moves.
                    TermCmd::Pointer(pointer) => match pointer_input(&mut term, pointer) {
                        PointerInput::Forward(bytes) => {
                            forward_mouse(session, &input, &bytes);
                            continue;
                        }
                        PointerInput::Selected => {}
                        PointerInput::Dropped => continue,
                    },
                    // Nothing to apply: the snapshot below reads the new
                    // palette.
                    TermCmd::Repaint => {}
                    TermCmd::CopySelection => {
                        // Read the text from the live selection, not a snapshot,
                        // so a fast drag's copy is exact. Commands are FIFO, so
                        // any queued Select ops have already been applied here.
                        if let Some(text) = selection_text(&term) {
                            term_sink(PtyEvent::SelectionCopied { session, text });
                        }
                    }
                    TermCmd::Foreground { status, job: now } => {
                        let before = activity.status;
                        if activity.poll(status) {
                            report_status(session, before, &activity, &term_sink, || {
                                pacer.publish_held(Instant::now(), || term_sink(screen(&term)));
                            });
                        }
                        if let Some(job) = news(&mut in_front, now) {
                            term_sink(PtyEvent::ForegroundJob { session, job });
                        }
                        // A poll changes no pixels; falling through to the
                        // snapshot below would redraw every session four times
                        // a second for nothing.
                        continue;
                    }
                    TermCmd::Eof { clean: c, code } => {
                        clean = c;
                        // The waiter races the reader: the exit is observed on
                        // the process while the last output chunks may still be
                        // in flight. Give them a short quiet window — a crash
                        // message is exactly what the surviving screen must show.
                        loop {
                            match ctrl_rx.recv_timeout(EOF_DRAIN_QUIET) {
                                Ok(TermCmd::Bytes(bytes)) => parser.advance(&mut term, &bytes),
                                // Anything else — chiefly a foreground poll,
                                // which ticks four times a second — says
                                // nothing about a session that has already
                                // exited, but it must not *end* the drain:
                                // matching only `Bytes` here would abandon the
                                // trailing output this window exists to catch.
                                Ok(_) => continue,
                                Err(_) => break,
                            }
                        }
                        // A dead pane looks alive until something says so;
                        // a clean exit closes its pane and needs no word.
                        if !clean {
                            parser.advance(&mut term, exit_banner(code).as_bytes());
                        }
                        break;
                    }
                }
                let now = Instant::now();
                pacer.changed(now, || term_sink(screen(&term)));
                if let Some(before) = status_from {
                    report_status(session, before, &activity, &term_sink, || {
                        pacer.publish_held(now, || term_sink(screen(&term)));
                    });
                }
            }
            // A final snapshot so any drained bytes reach the screen the tab
            // keeps showing on an unclean exit.
            term_sink(screen(&term));
            term_sink(PtyEvent::Exited { session, clean });
        })
        .unwrap_or_else(|_| {
            sink(PtyEvent::Exited {
                session,
                clean: false,
            });
            std::thread::spawn(|| {})
        })
}

#[cfg(test)]
mod tests {
    #[test]
    fn exit_banner_names_the_code_and_how_to_close() {
        assert_eq!(
            super::exit_banner(Some(9009)),
            "\r\n\x1b[0;2m[process exited with code 9009. Press Enter to close]\x1b[0m"
        );
        assert!(super::exit_banner(None).contains("[process exited. Press Enter"));
    }

    mod pacer {
        use super::super::*;

        const GAP: Duration = Duration::from_millis(8);

        #[test]
        fn the_first_change_goes_out_and_the_next_waits_out_the_gap() {
            let t0 = Instant::now();
            let mut pacer = ScreenPacer::new(GAP);
            let mut sent = 0;
            pacer.changed(t0, || sent += 1);
            assert_eq!((sent, pacer.due()), (1, None), "the first goes out at once");

            pacer.changed(t0 + Duration::from_millis(1), || sent += 1);
            assert_eq!(sent, 1, "the second is held");
            assert_eq!(pacer.due(), Some(t0 + GAP), "until the gap since the first");

            pacer.publish_due(t0 + GAP - Duration::from_millis(1), || sent += 1);
            assert_eq!(sent, 1, "not before it is due");
            pacer.publish_due(t0 + GAP, || sent += 1);
            assert_eq!((sent, pacer.due()), (2, None));
        }

        #[test]
        fn a_held_change_goes_out_on_demand_and_nothing_else_does() {
            let t0 = Instant::now();
            let mut pacer = ScreenPacer::new(GAP);
            let mut sent = 0;
            pacer.publish_held(t0, || sent += 1);
            assert_eq!(sent, 0, "nothing held, nothing sent");
            pacer.changed(t0, || sent += 1);
            pacer.changed(t0, || sent += 1);
            pacer.publish_held(t0, || sent += 1);
            assert_eq!((sent, pacer.due()), (2, None));
        }
    }

    mod next_job {
        use super::super::*;

        fn job(pid: u32, started: Option<&str>) -> Option<ForegroundJob> {
            Some(ForegroundJob {
                pid,
                started: started.map(str::to_owned),
            })
        }

        fn never(_: u32) -> Option<String> {
            panic!("a job already stamped must not be looked up again")
        }

        #[test]
        fn the_same_stamped_job_is_kept_without_a_lookup() {
            let before = job(4399, Some("Wed Oct  7 06:48:07 2026"));
            assert_eq!(next_job(before.clone(), Some(4399), never), before);
        }

        #[test]
        fn a_new_job_is_looked_up() {
            let before = job(4399, Some("Wed Oct  7 06:48:07 2026"));
            assert_eq!(
                next_job(before, Some(5000), |pid| Some(format!("start of {pid}"))),
                job(5000, Some("start of 5000"))
            );
        }

        #[test]
        fn a_job_whose_lookup_failed_is_looked_up_again() {
            assert_eq!(
                next_job(job(4399, None), Some(4399), |_| Some("late".to_owned())),
                job(4399, Some("late"))
            );
        }

        #[test]
        fn the_shell_back_in_front_is_no_job() {
            assert_eq!(next_job(job(4399, Some("x")), None, never), None);
        }
    }

    use super::*;

    #[test]
    fn a_repeated_announcement_is_not_news() {
        // The directory and the title both ride every prompt, so most chunks
        // repeat what the last one said. Forwarding those would wake the update
        // loop to change nothing — and, for the directory, do it once per
        // command for the whole life of the session.
        let mut seen = None;
        assert_eq!(
            news(&mut seen, Some("/tmp".to_owned())),
            Some("/tmp".to_owned()),
            "the first announcement is always news"
        );
        assert_eq!(
            news(&mut seen, Some("/tmp".to_owned())),
            None,
            "the same value again is not"
        );
        assert_eq!(
            news(&mut seen, Some("/tmp/x".to_owned())),
            Some("/tmp/x".to_owned()),
            "a different value is news again"
        );
    }

    #[test]
    fn saying_nothing_neither_reports_nor_forgets() {
        // A chunk of plain output announces nothing. That is not the session
        // going back to an unknown directory: the last one still stands, and
        // the next repeat of it must still be silent.
        let mut seen = Some("/tmp".to_owned());
        assert_eq!(news(&mut seen, None), None);
        assert_eq!(
            seen.as_deref(),
            Some("/tmp"),
            "silence must not clear what was last announced"
        );
        assert_eq!(news(&mut seen, Some("/tmp".to_owned())), None);
    }

    /// A writer that banks everything written, so a test can read back the
    /// replies [`PtyResponder`] sends to the child process.
    #[derive(Clone)]
    struct CaptureWriter(Arc<Mutex<Vec<u8>>>);

    impl Write for CaptureWriter {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().expect("capture lock").extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// Drive a real terminal thread over `chunks` and collect every status it
    /// reported — the wiring test for "bytes in, activity out", which no pure
    /// fold test can make: it is the terminal thread that decodes both dialects
    /// and decides what is worth emitting.
    fn statuses_reported(chunks: &[&str]) -> Vec<SessionStatus> {
        let steps: Vec<_> = chunks.iter().map(|chunk| (*chunk, Then::Go)).collect();
        statuses_reported_paced(&steps)
    }

    /// What a test does after sending a chunk.
    #[derive(Clone, Copy)]
    enum Then {
        Go,
        /// Wait until the thread has reported this many statuses in all.
        Reported(usize),
    }

    #[derive(Debug, Clone, PartialEq)]
    enum Seen {
        Status(SessionStatus),
        Screen(String),
        AltScreen(bool),
        /// The pid of the job reported in front, `None` for the shell.
        InFront(Option<u32>),
    }

    /// [`statuses_reported`], waiting after a chunk where a step says so.
    fn statuses_reported_paced(steps: &[(&str, Then)]) -> Vec<SessionStatus> {
        events_seen(steps)
            .into_iter()
            .filter_map(|seen| match seen {
                Seen::Status(status) => Some(status),
                _ => None,
            })
            .collect()
    }

    /// Drive a real terminal thread over `steps` and collect the statuses and
    /// screens it publishes, in order.
    fn events_seen(steps: &[(&str, Then)]) -> Vec<Seen> {
        let steps = steps
            .iter()
            .map(|(chunk, then)| (TermCmd::Bytes(chunk.as_bytes().to_vec()), *then))
            .collect();
        events_seen_paced(steps, SCREEN_INTERVAL)
    }

    /// [`events_seen`] over any commands, pacing screens by `screen_interval`.
    fn events_seen_paced(steps: Vec<(TermCmd, Then)>, screen_interval: Duration) -> Vec<Seen> {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let collected = seen.clone();
        let sink: EventSink = Arc::new(move |event| {
            let entry = match event {
                PtyEvent::Status { status, .. } => Seen::Status(status),
                PtyEvent::Output { screen, .. } => Seen::Screen(screen.text()),
                PtyEvent::AltScreen { on, .. } => Seen::AltScreen(on),
                PtyEvent::ForegroundJob { job, .. } => Seen::InFront(job.map(|job| job.pid)),
                _ => return,
            };
            collected.lock().expect("sink lock").push(entry);
        });
        let writer: SharedWriter = Arc::new(Mutex::new(Box::new(CaptureWriter(Arc::new(
            Mutex::new(Vec::new()),
        )))));
        let session = SessionId(std::num::NonZeroU64::new(1).expect("nonzero"));
        let (ctrl, ctrl_rx) = mpsc::channel();
        let term = spawn_term(
            session,
            ctrl_rx,
            (80, 24),
            writer,
            sink,
            Arc::new(RwLock::new(
                Palette::named("solarized-light").expect("known scheme"),
            )),
            screen_interval,
        );
        let reported = || {
            let seen = seen.lock().expect("sink lock");
            seen.iter()
                .filter(|seen| matches!(seen, Seen::Status(_)))
                .count()
        };
        for (cmd, then) in steps {
            ctrl.send(cmd).expect("terminal thread alive");
            if let Then::Reported(count) = then {
                // Generous: a loaded CI runner may be slow to run the timer,
                // and the assertion, not this wait, says what went wrong.
                let give_up = Instant::now() + Duration::from_secs(10);
                while reported() < count && Instant::now() < give_up {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        }
        drop(ctrl);
        term.join().expect("terminal thread ends");
        seen.lock().expect("sink lock").clone()
    }

    #[test]
    fn a_shell_reporting_its_prompt_reaches_idle_through_the_terminal_thread() {
        // End of the chain the bug broke: a plain shell's integration marks
        // must come out the other side as activity, or `wait_for_status` on a
        // shell can only ever time out.
        assert_eq!(
            statuses_reported(&["\u{1b}]133;A\u{07}"]),
            vec![SessionStatus::Idle]
        );
    }

    #[test]
    fn a_shell_command_cycle_reports_busy_then_idle() {
        assert_eq!(
            statuses_reported(&[
                "\u{1b}]133;A\u{07}",
                "\u{1b}]133;C\u{07}",
                "output\r\n",
                "\u{1b}]133;D;0\u{07}\u{1b}]133;A\u{07}",
            ]),
            vec![
                SessionStatus::Idle,
                SessionStatus::Busy,
                SessionStatus::Idle
            ],
            "only real transitions are emitted — plain output is not one"
        );
    }

    #[test]
    fn claude_titles_still_report_activity_through_the_terminal_thread() {
        // The other dialect, unchanged: a spinner title is work, `✳` is a
        // prompt once it stands, and the OSC 9 ping outranks both.
        assert_eq!(
            statuses_reported_paced(&[
                ("\u{1b}]0;\u{280B} Thinking…\u{07}", Then::Go),
                ("\u{1b}]0;\u{2733} claude\u{07}", Then::Reported(2)),
                ("\u{1b}]9;allow Bash?\u{07}", Then::Go),
            ]),
            vec![
                SessionStatus::Busy,
                SessionStatus::Idle,
                SessionStatus::Attention
            ]
        );
    }

    #[test]
    fn a_claude_turn_as_claude_code_2_1_titles_it_reads_busy_until_it_settles() {
        // The title sequence a recorded Claude Code 2.1.294 turn wrote under
        // termherd's environment: `✳` at its prompt, `◐`/`◑` alternating
        // while it works — tool calls included — then `✳` again, and the
        // waiting-for-input ping once it has sat idle for a minute. The next
        // turn must clear that ping: only work does. Each idle stands, as it
        // did in the recording, so none is mistaken for a blip mid-turn.
        let now = Then::Go;
        assert_eq!(
            statuses_reported_paced(&[
                ("\u{1b}]0;\u{2733} Claude Code\u{07}", now),
                ("\u{1b}]0;\u{25D0} Claude Code\u{07}", now),
                ("\u{1b}]0;\u{25D0} Sleep command test\u{07}", now),
                ("\u{1b}]0;\u{25D1} Sleep command test\u{07}", now),
                (
                    "\u{1b}]0;\u{2733} Sleep command test\u{07}",
                    Then::Reported(3)
                ),
                ("\u{1b}]9;Claude is waiting for your input\u{07}", now),
                ("\u{1b}]0;\u{25D0} Sleep command test\u{07}", now),
                (
                    "\u{1b}]0;\u{2733} Sleep command test\u{07}",
                    Then::Reported(6)
                ),
            ]),
            vec![
                SessionStatus::Idle,
                SessionStatus::Busy,
                SessionStatus::Idle,
                SessionStatus::Attention,
                SessionStatus::Busy,
                SessionStatus::Idle,
            ]
        );
    }

    #[test]
    fn a_brief_idle_title_between_two_busy_ones_is_not_reported() {
        // A background subagent's result restarting the agent: `✳` for
        // about 20 ms between two busy glyphs.
        assert_eq!(
            statuses_reported(&[
                "\u{1b}]0;\u{25D0} Claude Code\u{07}",
                "\u{1b}]0;\u{2733} Claude Code\u{07}",
                "\u{1b}]0;\u{25D1} Claude Code\u{07}",
            ]),
            vec![SessionStatus::Busy]
        );
    }

    #[test]
    fn an_idle_title_that_stands_past_the_hold_is_reported_with_no_further_output() {
        // Nothing follows Claude's last title of a turn: the thread's own
        // timer has to publish it.
        assert_eq!(
            statuses_reported_paced(&[
                ("\u{1b}]0;\u{25D0} Claude Code\u{07}", Then::Go),
                ("\u{1b}]0;\u{2733} Claude Code\u{07}", Then::Reported(2)),
            ]),
            vec![SessionStatus::Busy, SessionStatus::Idle]
        );
    }

    #[test]
    fn output_during_a_held_idle_still_reaches_the_screen() {
        // The hold's timer shares the loop with the screen's: output written
        // under a held idle must be drawn before the idle is published.
        let seen = events_seen(&[
            ("\u{1b}]0;\u{25D0} Claude Code\u{07}", Then::Go),
            ("\u{1b}]0;\u{2733} Claude Code\u{07}", Then::Go),
            ("hello", Then::Reported(2)),
        ]);
        let drawn = seen
            .iter()
            .position(|seen| matches!(seen, Seen::Screen(text) if text.contains("hello")));
        let idle = seen
            .iter()
            .position(|seen| *seen == Seen::Status(SessionStatus::Idle));
        assert!(
            drawn.is_some() && drawn < idle,
            "drawn at {drawn:?}, idle at {idle:?}"
        );
    }

    /// A screen interval no test outlasts: every screen after the first is
    /// held, so only the ordering rule can let it out before a status.
    const HELD: Duration = Duration::from_secs(60);

    fn bytes(chunk: &str) -> TermCmd {
        TermCmd::Bytes(chunk.as_bytes().to_vec())
    }

    /// Assert a screen showing `text` was published before `status`.
    fn assert_drawn_before(seen: &[Seen], text: &str, status: SessionStatus) {
        let drawn = seen
            .iter()
            .position(|seen| matches!(seen, Seen::Screen(screen) if screen.contains(text)));
        let reported = seen.iter().position(|seen| *seen == Seen::Status(status));
        assert!(
            reported.is_some() && drawn < reported && drawn.is_some(),
            "{text:?} drawn at {drawn:?}, {status:?} at {reported:?}: {seen:?}"
        );
    }

    #[test]
    fn the_chunk_that_changes_the_status_is_drawn_before_the_status() {
        let seen = events_seen_paced(
            vec![
                (bytes("first\r\n"), Then::Go),
                (bytes("\u{1b}]133;A\u{07}prompt-shown"), Then::Reported(1)),
            ],
            HELD,
        );
        assert_drawn_before(&seen, "prompt-shown", SessionStatus::Idle);
    }

    #[test]
    fn a_held_screen_is_drawn_before_a_status_from_the_foreground_poll() {
        let seen = events_seen_paced(
            vec![
                (bytes("first\r\n"), Then::Go),
                (bytes("second"), Then::Go),
                (
                    TermCmd::Foreground {
                        status: Some(SessionStatus::Idle),
                        job: None,
                    },
                    Then::Reported(1),
                ),
            ],
            HELD,
        );
        assert_drawn_before(&seen, "second", SessionStatus::Idle);
    }

    /// The out-of-band reports among `seen`: alternate-screen flips and jobs
    /// in front, in order.
    fn reports(seen: Vec<Seen>) -> Vec<Seen> {
        seen.into_iter()
            .filter(|seen| matches!(seen, Seen::AltScreen(_) | Seen::InFront(_)))
            .collect()
    }

    #[test]
    fn entering_and_leaving_the_alternate_screen_is_reported_on_change_only() {
        let seen = events_seen(&[
            ("\u{1b}[?1049h", Then::Go),
            ("drawn by the full-screen program", Then::Go),
            ("\u{1b}[?1049l", Then::Go),
            ("back at the prompt", Then::Go),
            ("\u{1b}[?1049h", Then::Go),
        ]);
        assert_eq!(
            reports(seen),
            [true, false, true].map(Seen::AltScreen).to_vec()
        );
    }

    fn reading(status: Option<SessionStatus>, pid: Option<u32>) -> (TermCmd, Then) {
        let job = status.map(|_| pid.map(|pid| ForegroundJob { pid, started: None }));
        (TermCmd::Foreground { status, job }, Then::Go)
    }

    /// A reading with no status to give but a job read all the same, as
    /// ConPTY makes them.
    fn status_less_reading(pid: Option<u32>) -> (TermCmd, Then) {
        let job = Some(pid.map(|pid| ForegroundJob { pid, started: None }));
        let status = None;
        (TermCmd::Foreground { status, job }, Then::Go)
    }

    #[test]
    fn a_job_read_without_a_status_is_still_reported_in_front() {
        let seen = events_seen_paced(
            vec![
                status_less_reading(None),
                status_less_reading(Some(4399)),
                status_less_reading(None),
            ],
            SCREEN_INTERVAL,
        );
        assert_eq!(
            reports(seen),
            [None, Some(4399), None].map(Seen::InFront).to_vec()
        );
    }

    #[test]
    fn the_first_foreground_reading_is_reported_even_with_the_shell_in_front() {
        // It is what tells "the shell is in front" from "the platform cannot
        // say", which a close confirmation has to tell apart.
        let seen = events_seen_paced(
            vec![
                reading(Some(SessionStatus::Idle), None),
                reading(Some(SessionStatus::Idle), None),
                reading(Some(SessionStatus::Busy), Some(4399)),
                reading(Some(SessionStatus::Busy), Some(4399)),
                reading(Some(SessionStatus::Idle), None),
            ],
            SCREEN_INTERVAL,
        );
        assert_eq!(
            reports(seen),
            [None, Some(4399), None].map(Seen::InFront).to_vec()
        );
    }

    #[test]
    fn a_reading_the_platform_could_not_make_reports_nothing_in_front() {
        let seen = events_seen_paced(vec![reading(None, None)], SCREEN_INTERVAL);
        assert_eq!(reports(seen), []);
    }

    #[test]
    fn a_held_screen_is_drawn_before_a_settled_idle() {
        let seen = events_seen_paced(
            vec![
                (bytes("\u{1b}]0;\u{25D0} Claude Code\u{07}"), Then::Go),
                (bytes("\u{1b}]0;\u{2733} Claude Code\u{07}"), Then::Go),
                (bytes("the answer"), Then::Reported(2)),
            ],
            HELD,
        );
        assert_drawn_before(&seen, "the answer", SessionStatus::Idle);
    }

    #[test]
    fn a_background_colour_query_is_answered_from_the_palette() {
        // A CLI's theme auto-detection (Claude's `theme: auto`) sends OSC 11
        // and picks light or dark from the reply; unanswered, it assumes
        // dark — so a light palette must actually be reported.
        let captured = Arc::new(Mutex::new(Vec::new()));
        let writer: SharedWriter = Arc::new(Mutex::new(Box::new(CaptureWriter(captured.clone()))));
        let palette = Palette::named("solarized-light").expect("known scheme");
        let mut term = Term::new(
            Config::default(),
            &TermSize::new(20, 5),
            PtyResponder {
                writer,
                palette: Arc::new(RwLock::new(palette.clone())),
            },
        );
        let mut parser: Processor = Processor::new();
        parser.advance(&mut term, b"\x1b]11;?\x1b\\");
        let reply =
            String::from_utf8(captured.lock().expect("capture lock").clone()).expect("utf8 reply");
        // Solarized-light background is 0xfdf6e3, reported in X11 rgb: form.
        assert!(
            reply.contains("rgb:fdfd/f6f6/e3e3"),
            "OSC 11 must report the palette background, got {reply:?}"
        );
    }

    #[test]
    fn a_foreground_colour_query_is_answered_from_the_palette() {
        let captured = Arc::new(Mutex::new(Vec::new()));
        let writer: SharedWriter = Arc::new(Mutex::new(Box::new(CaptureWriter(captured.clone()))));
        let palette = Palette::named("solarized-light").expect("known scheme");
        let mut term = Term::new(
            Config::default(),
            &TermSize::new(20, 5),
            PtyResponder {
                writer,
                palette: Arc::new(RwLock::new(palette.clone())),
            },
        );
        let mut parser: Processor = Processor::new();
        parser.advance(&mut term, b"\x1b]10;?\x1b\\");
        let reply =
            String::from_utf8(captured.lock().expect("capture lock").clone()).expect("utf8 reply");
        // Solarized-light foreground is 0x657b83.
        assert!(
            reply.contains("rgb:6565/7b7b/8383"),
            "OSC 10 must report the palette foreground, got {reply:?}"
        );
    }

    // --- the pointer, routed on the live mode -----------------------------

    use alacritty_terminal::event::VoidListener;
    use termherd_core::PointerKind;

    fn term_showing(bytes: &[u8]) -> Term<VoidListener> {
        let mut term = Term::new(Config::default(), &TermSize::new(10, 3), VoidListener);
        let mut parser: Processor = Processor::new();
        parser.advance(&mut term, bytes);
        term
    }

    /// With the child reading the mouse the press is its, as bytes, and the
    /// terminal's own selection is left alone — including by a drag the child's
    /// mode does not cover, which is dropped rather than selected.
    #[test]
    fn under_mouse_reporting_a_press_is_forwarded_and_selects_nothing() {
        let mut term = term_showing(b"hello wide\r\nworld\x1b[?1000h\x1b[?1006h");
        let press = pointer_input(&mut term, PointerEvent::left(PointerKind::Press, 6, 0));
        assert_eq!(
            press,
            PointerInput::Forward(b"\x1b[<0;7;1M".to_vec()),
            "the press is the child's"
        );
        let drag = pointer_input(&mut term, PointerEvent::left(PointerKind::Drag, 4, 1));
        assert_eq!(
            drag,
            PointerInput::Dropped,
            "click reporting does not cover a drag"
        );
        assert!(
            snapshot(&term, &Palette::default()).selection.is_empty(),
            "neither event touched the terminal's own selection"
        );
    }

    /// Reset the mode and the same gestures are the terminal's again.
    #[test]
    fn once_reporting_is_reset_the_pointer_selects_locally_again() {
        let mut term = term_showing(b"hello\x1b[?1002h\x1b[?1002l");
        let press = pointer_input(&mut term, PointerEvent::left(PointerKind::Press, 0, 0));
        let drag = pointer_input(&mut term, PointerEvent::left(PointerKind::Drag, 4, 0));
        assert_eq!(
            (press, drag),
            (PointerInput::Selected, PointerInput::Selected),
            "nothing goes to the child"
        );
        assert_eq!(term.selection_to_string().as_deref(), Some("hello"));
    }

    /// End to end through the terminal thread: the bytes a mouse-mode child
    /// receives for a click are written to the PTY's input, in the encoding
    /// it negotiated.
    #[test]
    fn a_click_over_a_mouse_mode_child_is_written_to_the_pty() {
        let captured = Arc::new(Mutex::new(Vec::new()));
        let writer: SharedWriter = Arc::new(Mutex::new(Box::new(CaptureWriter(captured.clone()))));
        let sink: EventSink = Arc::new(|_| {});
        let session = SessionId(std::num::NonZeroU64::new(1).expect("nonzero"));
        let (ctrl, ctrl_rx) = mpsc::channel();
        let term = spawn_term(
            session,
            ctrl_rx,
            (80, 24),
            writer,
            sink,
            Arc::new(RwLock::new(Palette::default())),
            SCREEN_INTERVAL,
        );
        ctrl.send(TermCmd::Bytes(b"\x1b[?1000h\x1b[?1006h".to_vec()))
            .expect("terminal thread alive");
        ctrl.send(TermCmd::Pointer(PointerEvent::left(
            PointerKind::Click,
            4,
            2,
        )))
        .expect("terminal thread alive");
        drop(ctrl);
        term.join().expect("terminal thread ends");
        assert_eq!(
            captured.lock().expect("capture lock").as_slice(),
            b"\x1b[<0;5;3M\x1b[<0;5;3m"
        );
    }

    #[test]
    fn a_burst_of_output_is_coalesced_and_ends_on_its_last_line() {
        const CHUNKS: usize = 2000;
        let screens = Arc::new(Mutex::new(Vec::new()));
        let collected = screens.clone();
        let sink: EventSink = Arc::new(move |event| {
            if let PtyEvent::Output { screen, .. } = event {
                collected.lock().expect("sink lock").push(screen);
            }
        });
        let writer: SharedWriter = Arc::new(Mutex::new(Box::new(CaptureWriter(Arc::new(
            Mutex::new(Vec::new()),
        )))));
        let session = SessionId(std::num::NonZeroU64::new(1).expect("nonzero"));
        let (ctrl, ctrl_rx) = mpsc::channel();
        let term = spawn_term(
            session,
            ctrl_rx,
            (80, 24),
            writer,
            sink,
            Arc::new(RwLock::new(Palette::default())),
            SCREEN_INTERVAL,
        );
        for n in 1..=CHUNKS {
            ctrl.send(TermCmd::Bytes(format!("line {n}\r\n").into_bytes()))
                .expect("terminal thread alive");
        }
        drop(ctrl);
        term.join().expect("terminal thread ends");
        let screens = screens.lock().expect("sink lock");
        assert!(
            screens.len() < CHUNKS / 10,
            "{} screens for {CHUNKS} chunks: output is not coalesced",
            screens.len()
        );
        let last = screens.last().expect("at least the final screen");
        let text: Vec<String> = last
            .lines
            .iter()
            .map(|row| row.iter().map(|cell| cell.c).collect::<String>())
            .collect();
        assert!(
            text.iter()
                .any(|row| row.trim_end() == format!("line {CHUNKS}")),
            "the last screen must show the last line, got {text:?}"
        );
    }
}
