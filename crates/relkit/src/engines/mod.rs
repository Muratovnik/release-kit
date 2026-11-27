//! Pinned external engines: provisioning, verification and their runs.

pub mod provision;
pub mod run;
pub mod snapshot;

/// An engine relkit runs at a pinned version.
pub struct Pin {
    /// The name `--version --json` reports it under.
    pub name: &'static str,
    pub version: &'static str,
}

pub const BETTERLEAKS: Pin = Pin {
    name: "betterleaks",
    version: "1.8.1",
};

pub const LYCHEE: Pin = Pin {
    name: "lychee",
    version: "0.24.2",
};

/// The changelog generator `notes --draft` runs.
pub const GIT_CLIFF: Pin = Pin {
    name: "git-cliff",
    version: "2.14.1",
};

/// Every pinned engine, in the order `--version --json` lists them.
pub const PINS: [Pin; 3] = [BETTERLEAKS, LYCHEE, GIT_CLIFF];
