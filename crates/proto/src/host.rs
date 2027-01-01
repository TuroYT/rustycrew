//! What the server does on the machine it runs on: keeping it awake, and looking for a
//! newer RustyCrew.

use crate::Millis;
use serde::{Deserialize, Serialize};

/// Whether the machine is kept awake for the agents.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Awake {
    /// It is, right now.
    pub held: bool,
    /// Why it could not be the last time it was tried.
    pub problem: Option<AwakeProblem>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AwakeProblem {
    /// The program of the system that does it is not there.
    Missing,
    /// The system said no.
    Refused,
    /// From a newer peer. Cannot be sent.
    #[serde(other, skip_serializing)]
    Unknown,
}

/// What is known of the releases of RustyCrew.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateStatus {
    /// The release newer than this server, if the last look found one.
    pub newer: Option<NewerRelease>,
    /// When an answer last came. `None` before the first one.
    pub checked_at: Option<Millis>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewerRelease {
    pub version: String,
    /// Its page, with what changed and the files.
    pub url: String,
}
