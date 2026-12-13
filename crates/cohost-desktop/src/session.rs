//! The window's session as a pure state machine (DESK-WIN-001, DESK-WIN-006, DESK-WIN-008, DESK-UNL-001, DESK-UNL-003, DESK-UNL-006, DESK-UNL-008,
//! DESK-HEAD-001, DESK-HEAD-005, DESK-HEAD-006, DESK-HEAD-008 to DESK-HEAD-010): what the server's modes and the window's fortunes ask
//! of the app. `Session::step` takes one
//! input and answers the actions the run loop carries out; it does no I/O, so every rule is tested without a server or a window.

use cohost_dashboard::recovery::Cause;

/// Which mode the server is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Normal,
    Recovery(Cause),
    /// Setup mode: the settings store holds no control token (DASH-HOST-SETUP-001).
    Setup,
}

impl Mode {
    /// Whether the server can make a session cookie in this mode: normal mode, and recovery mode with the cause `invalid-settings`
    /// (DASH-HOST-RCV-028); never setup mode, which has no session key. An app link is made, opened and printed in every mode; where no session can be made it gives the owner
    /// session alone, and so nothing to a browser on another machine.
    pub fn allows_session(self) -> bool {
        matches!(self, Mode::Normal | Mode::Recovery(Cause::Invalid))
    }

    /// What a printed link opens in a mode where it works only in a browser on this machine (DESK-HEAD-010); none in a mode whose
    /// link gives a browser on another machine a session.
    pub fn only_here(self) -> Option<Screen> {
        match self {
            Mode::Setup => Some(Screen::Setup),
            Mode::Recovery(_) if !self.allows_session() => Some(Screen::Recovery),
            Mode::Normal | Mode::Recovery(_) => None,
        }
    }
}

/// The screen a printed link opens where the link gives nothing to a browser on another machine (DESK-HEAD-010).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Recovery,
    Setup,
}

impl Screen {
    /// The line written under the unlock line (DESK-HEAD-010).
    pub fn line(self) -> &'static str {
        match self {
            Screen::Recovery => {
                "This link works only in a browser on this machine: it opens the recovery screen."
            }
            Screen::Setup => {
                "This link works only in a browser on this machine: it opens the setup screen."
            }
        }
    }
}

/// What happened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    /// The library told the app that recovery mode was entered or its cause changed (DSRV-EMB-007); `address` is the window's address.
    Entered {
        cause: Cause,
        address: String,
    },
    /// The library told the app that setup mode was entered (DSRV-EMB-026); `address` is the window's address.
    SetupEntered {
        address: String,
    },
    /// The library told the app that normal mode started after setup mode or recovery mode (DSRV-EMB-008).
    Left,
    /// The start returned normal operation; `address` is the window's address.
    Running {
        address: String,
    },
    /// The attempt to open the window ended.
    Opened,
    CouldNotOpen {
        cause: String,
    },
    /// A load of the open window failed. `unredeemed` is true when it carried an unlock link the server did not report redeemed
    /// (DESK-UNL-007); `generation` is the number its `Action::Load` carried.
    LoadFailed {
        generation: u64,
        cause: String,
        unredeemed: bool,
    },
    /// The window ended without the user closing it (DESK-HEAD-006).
    WindowEnded,
}

/// What the run loop does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Try to open the window, on a fresh app link of the mode that holds when the attempt gets to the window (DESK-UNL-001);
    /// `address` is the page address of the mode the plan was made for.
    OpenWindow { address: String },
    /// Have the open window load a fresh app link of the mode that holds, whose page address is `address` (DESK-UNL-006,
    /// DESK-UNL-008): the server reported a mode. `generation` numbers the loads in the order they were asked for; only the outcome of
    /// the latest counts (DESK-WIN-006).
    Load { address: String, generation: u64 },
    /// Write the one warning that a load failed and the window stays open (DESK-WIN-007).
    WarnLoad { cause: String },
    /// The navigation policy's origin is now `address`.
    Origin { address: String },
    /// Write the one warning that the app runs without a window, naming `cause`.
    WarnHeadless { cause: String },
    /// Write the unlock line from a fresh app link (DESK-HEAD-008, DESK-HEAD-009) and, when `only_here` names a screen, the line
    /// under it saying that the link works only in a browser on this machine and what it opens (DESK-HEAD-010).
    PrintUnlockLine { only_here: Option<Screen> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// No mode was ready yet.
    Waiting,
    /// The attempt to open the window is running.
    Opening,
    Windowed,
    Headless,
}

/// The session. It holds no address or link of its own beyond the latest mode, so that it can be told, and tell, what the run loop does.
#[derive(Debug)]
pub struct Session {
    phase: Phase,
    /// The mode that holds now and the window address of it.
    mode: Option<Mode>,
    address: String,
    /// The window ended while the attempt was still returning: acted on once the attempt is handled.
    ended_early: bool,
    /// What the window's attempt opened on.
    attempted: Option<(Mode, String)>,
    /// Setup mode or recovery mode holds, and the two reports that end it for normal mode have been told or not.
    in_recovery: bool,
    left_told: bool,
    running: Option<String>,
    /// The number of the latest `Action::Load`.
    generation: u64,
}

impl Default for Session {
    fn default() -> Self {
        Session::new()
    }
}

impl Session {
    pub fn new() -> Session {
        Session {
            phase: Phase::Waiting,
            mode: None,
            address: String::new(),
            ended_early: false,
            attempted: None,
            in_recovery: false,
            left_told: false,
            running: None,
            generation: 0,
        }
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// The unlock line of the mode that holds.
    fn print_line(&self) -> Action {
        Action::PrintUnlockLine {
            only_here: self.mode.and_then(Mode::only_here),
        }
    }

    /// The window's attempt starts on the mode that holds now.
    fn first_ready(&mut self, actions: &mut Vec<Action>) {
        let mode = self.mode.expect("a mode is ready");
        self.phase = Phase::Opening;
        self.attempted = Some((mode, self.address.clone()));
        actions.push(Action::OpenWindow {
            address: self.address.clone(),
        });
    }

    /// Normal mode follows setup mode or recovery mode once both reports of it are in: the address is the normal one.
    fn try_leave(&mut self) -> Vec<Action> {
        if !(self.in_recovery && self.left_told && self.running.is_some()) {
            return Vec::new();
        }
        self.in_recovery = false;
        self.left_told = false;
        self.mode = Some(Mode::Normal);
        self.address = self.running.take().unwrap_or_default();
        let mut actions = vec![Action::Origin {
            address: self.address.clone(),
        }];
        match self.phase {
            Phase::Windowed => {
                let load = self.load();
                actions.push(load);
            }
            Phase::Headless => actions.push(self.print_line()),
            Phase::Waiting | Phase::Opening => {}
        }
        actions
    }

    /// A load of a fresh app link for the mode that holds, numbered after the ones before it.
    fn load(&mut self) -> Action {
        self.generation += 1;
        Action::Load {
            address: self.address.clone(),
            generation: self.generation,
        }
    }

    /// The fall back to running without a window, in any mode: the one warning, then the unlock line (DESK-HEAD-008).
    fn headless(&mut self, cause: String) -> Vec<Action> {
        self.phase = Phase::Headless;
        vec![Action::WarnHeadless { cause }, self.print_line()]
    }

    /// The server reported setup mode, or recovery mode or a change of its cause: the mode holds, and the window, or the terminal
    /// line, follows it (DESK-WIN-006, DESK-WIN-008, DESK-UNL-006, DESK-HEAD-009).
    fn entered(&mut self, mode: Mode, address: String) -> Vec<Action> {
        self.mode = Some(mode);
        self.address = address.clone();
        self.in_recovery = true;
        self.left_told = false;
        self.running = None;
        let mut actions = vec![Action::Origin { address }];
        match self.phase {
            Phase::Waiting => self.first_ready(&mut actions),
            Phase::Opening => {}
            Phase::Windowed => {
                let load = self.load();
                actions.push(load);
            }
            Phase::Headless => actions.push(self.print_line()),
        }
        actions
    }

    /// One input in, the actions out.
    // @spec DESK-WIN-008
    // @spec DESK-WIN-001, DESK-WIN-004, DESK-WIN-006, DESK-UNL-001, DESK-UNL-003, DESK-HEAD-001, DESK-HEAD-005, DESK-HEAD-006, DESK-HEAD-008, DESK-HEAD-009, DESK-HEAD-010, DESK-UNL-005, DESK-UNL-006, DESK-UNL-007, DESK-UNL-008, DESK-WIN-007
    pub fn step(&mut self, input: Input) -> Vec<Action> {
        match input {
            Input::Entered { cause, address } => self.entered(Mode::Recovery(cause), address),
            Input::SetupEntered { address } => self.entered(Mode::Setup, address),
            Input::Running { address } => {
                if self.in_recovery {
                    self.running = Some(address);
                    return self.try_leave();
                }
                if self.phase != Phase::Waiting {
                    return Vec::new();
                }
                self.mode = Some(Mode::Normal);
                self.address = address.clone();
                let mut actions = vec![Action::Origin { address }];
                self.first_ready(&mut actions);
                actions
            }
            Input::Left => {
                if !self.in_recovery {
                    return Vec::new();
                }
                self.left_told = true;
                self.try_leave()
            }
            Input::Opened => {
                if self.phase != Phase::Opening {
                    return Vec::new();
                }
                self.phase = Phase::Windowed;
                if self.ended_early {
                    self.ended_early = false;
                    return self.headless("the window ended without being closed".to_string());
                }
                let latest = self.mode.map(|m| (m, self.address.clone()));
                if latest != self.attempted {
                    return vec![self.load()];
                }
                Vec::new()
            }
            Input::CouldNotOpen { cause } => {
                if !matches!(self.phase, Phase::Opening | Phase::Windowed) {
                    return Vec::new();
                }
                self.ended_early = false;
                self.headless(cause)
            }
            Input::LoadFailed {
                generation,
                cause,
                unredeemed,
            } => {
                if self.phase != Phase::Windowed || generation != self.generation {
                    return Vec::new();
                }
                if unredeemed {
                    self.headless(cause)
                } else {
                    vec![Action::WarnLoad { cause }]
                }
            }
            Input::WindowEnded => match self.phase {
                Phase::Windowed => {
                    self.headless("the window ended without being closed".to_string())
                }
                Phase::Opening => {
                    self.ended_early = true;
                    Vec::new()
                }
                Phase::Waiting | Phase::Headless => Vec::new(),
            },
        }
    }
}
