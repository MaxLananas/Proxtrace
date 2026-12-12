//! Keeping a public address alive, and saying so when it cannot.
//!
//! The helper is a child process that prints an address and then either keeps running or dies. Both outcomes are
//! normal, so neither is allowed to be a surprise:
//!
//! - A child that dies is restarted with a growing delay, because a crash loop hammering Cloudflare gets the user
//!   rate limited and looks like an attack from the outside.
//! - A child that keeps dying gives up, loudly, after a bounded number of attempts. An app that silently retries
//!   for an hour has told the user nothing.
//! - A restart produces a new address, because a quick tunnel is not stable across restarts. The old address is
//!   dead the moment its child is, and anything still holding it must be told.
//!
//! What this module deliberately does not do: start the child itself. Starting a process is the platform layer's
//! job, and keeping it behind `Launcher` is what lets every rule below be tested without spawning anything.

use crate::address;

/// Delays between restarts, in order. The last one repeats.
pub const BACKOFF_MS: [u64; 5] = [1_000, 2_000, 4_000, 8_000, 15_000];

/// How many times in a row we will start again before giving up.
pub const MAX_RESTARTS: u32 = 5;

/// A run that lasted this long is treated as a success that ended, not as a failure that happened.
pub const HEALTHY_RUN_MS: u64 = 60_000;

pub fn backoff_ms(attempt: u32) -> u64 {
    let index = (attempt as usize).min(BACKOFF_MS.len() - 1);
    BACKOFF_MS[index]
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TunnelState {
    /// Nothing has been started.
    Idle,
    /// A child is running and has not printed an address yet.
    Starting { attempt: u32 },
    /// An address is public. `since_ms` is when it appeared.
    Live { url: String, since_ms: u64 },
    /// No child is running. The next one starts at `at_ms`.
    Restarting { attempt: u32, at_ms: u64 },
    /// We stopped trying, and this is why.
    GaveUp { reason: &'static str },
    /// Someone asked for it to stop.
    Stopped,
}

impl TunnelState {
    pub fn as_str(&self) -> &'static str {
        match self {
            TunnelState::Idle => "idle",
            TunnelState::Starting { .. } => "starting",
            TunnelState::Live { .. } => "live",
            TunnelState::Restarting { .. } => "restarting",
            TunnelState::GaveUp { .. } => "gave_up",
            TunnelState::Stopped => "stopped",
        }
    }

    pub fn url(&self) -> Option<&str> {
        match self {
            TunnelState::Live { url, .. } => Some(url),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TunnelEvent {
    /// A new public address. Emitted once per address, never twice for the same one.
    Address { url: String, attempt: u32 },
    /// The child ended. `code` is what it exited with, when the platform could tell us.
    Exited { code: Option<i32> },
    /// Another attempt is scheduled. The screen can show the countdown rather than a frozen address.
    RestartScheduled { attempt: u32, in_ms: u64 },
    /// No more attempts. This is the one the user must see.
    GaveUp { reason: &'static str },
    Stopped,
}

/// One running child, seen through the two things the supervisor cares about: what it says, and whether it has
/// ended.
pub trait Handle {
    /// The next line from the child's error stream, if one is waiting. Never blocks.
    fn try_line(&mut self) -> Option<String>;
    /// `None` while it runs, `Some(code)` once it has ended.
    fn exited(&mut self) -> Option<Option<i32>>;
    /// Ask it to stop, and do not wait forever for it to agree.
    fn stop(&mut self);
}

pub trait Launcher {
    fn start(&mut self) -> Result<Box<dyn Handle>, String>;
}

pub struct Supervisor<L: Launcher> {
    launcher: L,
    state: TunnelState,
    handle: Option<Box<dyn Handle>>,
    /// Consecutive failures, reset by a run that lasted.
    failures: u32,
    /// When the current child started, so a long run is not counted as a failure.
    child_started_ms: u64,
    /// What we last told the world, so the same address is not announced twice.
    announced: Option<String>,
}

impl<L: Launcher> Supervisor<L> {
    pub fn new(launcher: L) -> Self {
        Supervisor {
            launcher,
            state: TunnelState::Idle,
            handle: None,
            failures: 0,
            child_started_ms: 0,
            announced: None,
        }
    }

    pub fn state(&self) -> &TunnelState {
        &self.state
    }

    pub fn attempts(&self) -> u32 {
        self.failures
    }

    /// Start for the first time. A second call while anything is already running is refused, because two children
    /// means two public addresses and one of them is a stranger to the screen.
    pub fn start(&mut self, now_ms: u64) -> Result<(), String> {
        if !matches!(self.state, TunnelState::Idle | TunnelState::Stopped | TunnelState::GaveUp { .. }) {
            return Err("already running".to_string());
        }
        self.failures = 0;
        self.announced = None;
        self.spawn(0, now_ms)
    }

    fn spawn(&mut self, attempt: u32, now_ms: u64) -> Result<(), String> {
        match self.launcher.start() {
            Ok(handle) => {
                self.handle = Some(handle);
                self.child_started_ms = now_ms;
                self.state = TunnelState::Starting { attempt };
                Ok(())
            }
            Err(reason) => {
                // A launcher that cannot start at all is a different condition from a child that dies: there is
                // nothing to wait for, so this is a definite failure rather than a scheduled retry.
                self.failures = MAX_RESTARTS + 1;
                self.state = TunnelState::GaveUp { reason: "the tunnel helper could not be started" };
                Err(reason)
            }
        }
    }

    /// Called on a timer. Never blocks, never sleeps, and safe to call as often as the caller likes.
    pub fn poll(&mut self, now_ms: u64) -> Vec<TunnelEvent> {
        let mut events = Vec::new();

        if let TunnelState::Restarting { attempt, at_ms } = self.state.clone() {
            if now_ms >= at_ms {
                if let Err(_) = self.spawn(attempt, now_ms) {
                    events.push(TunnelEvent::GaveUp { reason: "the tunnel helper could not be started" });
                }
            }
            return events;
        }

        // What the child says, before asking whether it is still alive: a child can print its address and exit in
        // the same breath, and losing that address would leave the screen empty for no reason.
        while let Some(line) = self.handle.as_mut().and_then(|h| h.try_line()) {
            if let Some(url) = address::extract(&line) {
                if self.announced.as_deref() != Some(url.as_str()) {
                    let attempt = match self.state {
                        TunnelState::Starting { attempt } => attempt,
                        _ => 0,
                    };
                    self.announced = Some(url.clone());
                    self.state = TunnelState::Live { url: url.clone(), since_ms: now_ms };
                    events.push(TunnelEvent::Address { url, attempt });
                }
            }
        }

        if let Some(code) = self.handle.as_mut().and_then(|h| h.exited()) {
            self.handle = None;
            events.push(TunnelEvent::Exited { code });

            // A run that lasted is allowed to have ended. It does not spend one of the attempts.
            let lived = now_ms.saturating_sub(self.child_started_ms);
            if lived >= HEALTHY_RUN_MS {
                self.failures = 0;
            }
            self.failures += 1;

            if self.failures > MAX_RESTARTS {
                let reason = "the tunnel helper kept stopping";
                self.state = TunnelState::GaveUp { reason };
                events.push(TunnelEvent::GaveUp { reason });
            } else {
                let in_ms = backoff_ms(self.failures - 1);
                self.state = TunnelState::Restarting { attempt: self.failures, at_ms: now_ms + in_ms };
                events.push(TunnelEvent::RestartScheduled { attempt: self.failures, in_ms });
            }
        }

        events
    }

    /// Stop the child and stay stopped. The address is gone the moment this returns.
    pub fn stop(&mut self) -> Vec<TunnelEvent> {
        if let Some(handle) = self.handle.as_mut() {
            handle.stop();
        }
        self.handle = None;
        self.announced = None;
        self.state = TunnelState::Stopped;
        vec![TunnelEvent::Stopped]
    }

    /// Whether the caller should keep polling. A screen that knows nothing more will happen can stop asking.
    pub fn is_finished(&self) -> bool {
        matches!(self.state, TunnelState::GaveUp { .. } | TunnelState::Stopped)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    struct FakeChild {
        lines: VecDeque<String>,
        exit_after_lines: bool,
        code: Option<i32>,
        stopped: bool,
        exited: bool,
    }

    impl FakeChild {
        fn saying(lines: &[&str]) -> Self {
            FakeChild {
                lines: lines.iter().map(|s| s.to_string()).collect(),
                exit_after_lines: false,
                code: Some(0),
                stopped: false,
                exited: false,
            }
        }

        fn dying(code: i32) -> Self {
            FakeChild { lines: VecDeque::new(), exit_after_lines: true, code: Some(code), stopped: false, exited: false }
        }
    }

    impl Handle for FakeChild {
        fn try_line(&mut self) -> Option<String> {
            if self.stopped {
                return None;
            }
            self.lines.pop_front()
        }
        fn exited(&mut self) -> Option<Option<i32>> {
            if self.stopped {
                return None;
            }
            if self.exited {
                return Some(self.code);
            }
            if self.exit_after_lines && self.lines.is_empty() {
                self.exited = true;
                return Some(self.code);
            }
            None
        }
        fn stop(&mut self) {
            self.stopped = true;
        }
    }

    struct FakeLauncher {
        children: Vec<FakeChild>,
        started: u32,
        fail: bool,
    }

    impl FakeLauncher {
        fn new(children: Vec<FakeChild>) -> Self {
            FakeLauncher { children, started: 0, fail: false }
        }
    }

    impl Launcher for FakeLauncher {
        fn start(&mut self) -> Result<Box<dyn Handle>, String> {
            self.started += 1;
            if self.fail {
                return Err("no helper".to_string());
            }
            // Running out of scripted children means "keeps running quietly", which is what a healthy helper
            // looks like once it has finished printing.
            if self.children.is_empty() {
                return Ok(Box::new(FakeChild::saying(&[])));
            }
            Ok(Box::new(self.children.remove(0)))
        }
    }

    const T: u64 = 1_000_000;

    #[test]
    fn a_line_with_the_address_makes_it_live() {
        let child = FakeChild::saying(&["INF |  https://one-two-three.trycloudflare.com  |"]);
        let mut supervisor = Supervisor::new(FakeLauncher::new(vec![child]));
        supervisor.start(T).unwrap();

        let events = supervisor.poll(T + 10);
        assert_eq!(
            events,
            vec![TunnelEvent::Address { url: "https://one-two-three.trycloudflare.com".to_string(), attempt: 0 }]
        );
        assert_eq!(supervisor.state().url(), Some("https://one-two-three.trycloudflare.com"));
    }

    #[test]
    fn the_same_address_is_announced_once_even_if_printed_twice() {
        let child = FakeChild::saying(&[
            "INF |  https://same-host.trycloudflare.com  |",
            "INF |  https://same-host.trycloudflare.com  |",
        ]);
        let mut supervisor = Supervisor::new(FakeLauncher::new(vec![child]));
        supervisor.start(T).unwrap();

        let first = supervisor.poll(T + 10);
        let second = supervisor.poll(T + 20);
        assert_eq!(first.len(), 1);
        assert!(second.is_empty(), "the same address was announced twice: {:?}", second);
    }

    #[test]
    fn noise_is_ignored_without_losing_the_address_behind_it() {
        let child = FakeChild::saying(&[
            "INF Thank you for trying Cloudflare Tunnel",
            "ERR failed to request quick Tunnel: dial tcp: no route",
            "INF |  https://found-it-anyway.trycloudflare.com  |",
        ]);
        let mut supervisor = Supervisor::new(FakeLauncher::new(vec![child]));
        supervisor.start(T).unwrap();
        let events = supervisor.poll(T + 10);
        assert_eq!(events.len(), 1);
        assert_eq!(supervisor.state().url(), Some("https://found-it-anyway.trycloudflare.com"));
    }

    #[test]
    fn a_dead_child_is_restarted_only_after_the_delay() {
        let launcher = FakeLauncher::new(vec![FakeChild::dying(1), FakeChild::saying(&[])]);
        // The first poll schedules the retry, so the launcher must be inspected through the supervisor.
        let mut supervisor = Supervisor::new(launcher);
        supervisor.start(T).unwrap();

        let events = supervisor.poll(T + 10);
        assert_eq!(events[0], TunnelEvent::Exited { code: Some(1) });
        assert_eq!(events[1], TunnelEvent::RestartScheduled { attempt: 1, in_ms: 1_000 });
        assert_eq!(supervisor.state().as_str(), "restarting");

        // Too early: nothing happens.
        assert!(supervisor.poll(T + 1_009).is_empty());
        assert_eq!(supervisor.state().as_str(), "restarting");

        // Exactly at the delay: the next child starts.
        supervisor.poll(T + 1_010);
        assert_eq!(supervisor.state().as_str(), "starting");
    }

    #[test]
    fn a_restart_produces_a_new_address_and_the_old_one_is_gone() {
        let launcher = FakeLauncher::new(vec![
            FakeChild::saying(&["INF |  https://first-address.trycloudflare.com  |"]),
            FakeChild::saying(&["INF |  https://second-address.trycloudflare.com  |"]),
        ]);
        let mut supervisor = Supervisor::new(launcher);
        supervisor.start(T).unwrap();
        supervisor.poll(T + 10);
        assert_eq!(supervisor.state().url(), Some("https://first-address.trycloudflare.com"));

        // Kill the first child by making it die: only the fake knows, so replace the handle with a dying one.
        supervisor.replace_for_test(Box::new(FakeChild::dying(9)));
        let events = supervisor.poll(T + 20);
        assert!(events.iter().any(|e| matches!(e, TunnelEvent::RestartScheduled { .. })));

        supervisor.poll(T + 2_000);
        let events = supervisor.poll(T + 2_010);
        assert_eq!(
            events,
            vec![TunnelEvent::Address { url: "https://second-address.trycloudflare.com".to_string(), attempt: 1 }],
            "the second address was not announced as new"
        );
        assert_eq!(supervisor.state().url(), Some("https://second-address.trycloudflare.com"));
    }

    #[test]
    fn repeated_failures_give_up_loudly() {
        let children: Vec<FakeChild> = (0..8).map(|_| FakeChild::dying(1)).collect();
        let launcher = FakeLauncher::new(children);
        let mut supervisor = Supervisor::new(launcher);
        supervisor.start(T).unwrap();

        let mut now = T;
        let mut gave_up = None;
        for _ in 0..12 {
            now += 20_000;
            for event in supervisor.poll(now) {
                if let TunnelEvent::GaveUp { reason } = event {
                    gave_up = Some(reason);
                }
            }
            if gave_up.is_some() {
                break;
            }
        }
        assert_eq!(gave_up, Some("the tunnel helper kept stopping"));
        assert!(supervisor.is_finished());
        assert_eq!(supervisor.poll(now + 60_000), vec![], "it kept trying after giving up");
    }

    #[test]
    fn a_run_that_lasted_is_not_held_against_the_next_one() {
        let children = vec![
            FakeChild::saying(&["INF |  https://long-lived.trycloudflare.com  |"]),
            FakeChild::saying(&["INF |  https://after-restart.trycloudflare.com  |"]),
        ];
        let launcher = FakeLauncher::new(children);
        let mut supervisor = Supervisor::new(launcher);
        supervisor.start(T).unwrap();
        supervisor.poll(T + 10);
        assert_eq!(supervisor.attempts(), 0);

        // It lasted well past the healthy threshold, then died.
        supervisor.replace_for_test(Box::new(FakeChild::dying(0)));
        let events = supervisor.poll(T + HEALTHY_RUN_MS + 1_000);
        assert_eq!(events[1], TunnelEvent::RestartScheduled { attempt: 1, in_ms: 1_000 }, "a long run paid a failure");
        assert_eq!(supervisor.attempts(), 1);
    }

    #[test]
    fn stopping_kills_the_child_and_cannot_be_restarted_into() {
        let launcher = FakeLauncher::new(vec![FakeChild::saying(&["INF |  https://live.trycloudflare.com  |"])]);
        let mut supervisor = Supervisor::new(launcher);
        supervisor.start(T).unwrap();
        supervisor.poll(T + 10);

        assert_eq!(supervisor.stop(), vec![TunnelEvent::Stopped]);
        assert_eq!(supervisor.state().as_str(), "stopped");
        assert!(supervisor.poll(T + 60_000).is_empty());
        assert!(supervisor.is_finished());
    }

    #[test]
    fn two_children_at_once_is_refused() {
        let launcher = FakeLauncher::new(vec![FakeChild::saying(&[])]);
        let mut supervisor = Supervisor::new(launcher);
        supervisor.start(T).unwrap();
        assert!(supervisor.start(T + 1).is_err());
    }

    #[test]
    fn a_launcher_that_cannot_start_is_a_definite_failure() {
        let mut launcher = FakeLauncher::new(vec![]);
        launcher.fail = true;
        let mut supervisor = Supervisor::new(launcher);
        assert!(supervisor.start(T).is_err());
        assert_eq!(supervisor.state().as_str(), "gave_up");
        assert!(supervisor.is_finished());
    }

    impl<L: Launcher> Supervisor<L> {
        /// Test only: swap the running child for one that will die, so a live-then-dead sequence can be built
        /// without a real process.
        fn replace_for_test(&mut self, child: Box<dyn Handle>) {
            self.handle = Some(child);
        }
    }

}
