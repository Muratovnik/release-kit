//! Why a step of a command did not complete, in the classes the command reports apart.

use std::fmt;

/// A step that did not complete. The class decides the error code and exit status the
/// command reports; the message is for a person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fault {
    /// The step could not complete, for the reason given.
    Failed(String),
    /// Ctrl-C or a termination request asked relkit to stop.
    Interrupted,
    /// Processes relkit started may still be running: their state must be kept for
    /// inspection, not cleaned up.
    CleanupUnconfirmed(String),
    /// The step needs something this implementation does not carry yet.
    NotImplemented(String),
}

impl Fault {
    pub fn failed(message: impl Into<String>) -> Fault {
        Fault::Failed(message.into())
    }
}

impl fmt::Display for Fault {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Fault::Failed(message)
            | Fault::CleanupUnconfirmed(message)
            | Fault::NotImplemented(message) => formatter.write_str(message),
            Fault::Interrupted => {
                formatter.write_str("Command interrupted; inspect state before retrying")
            }
        }
    }
}

impl std::error::Error for Fault {}
