//! The enforcement mode every policy guard reads.
//!
//! Re-exported as [`crate::policy::Mode`], which is the path callers use.

use serde::{Deserialize, Serialize};

/// What the guard does with the violations it finds.
///
/// This is a typed enum rather than the free-form string other config fields
/// use: a typo in `mode` must be a loud config error, never a silently inert
/// guard.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// The guard is inert. The default.
    #[default]
    Off,
    /// Record what the two scope checks would refuse. Never deny, never print.
    /// Every guard that cannot record silently treats this as [`Mode::Off`].
    Observe,
    /// Compute and report violations, but never deny.
    Advise,
    /// Deny violations.
    Enforce,
}

impl Mode {
    /// Whether this mode weakens enforcement relative to `other`.
    #[must_use]
    pub fn is_lower_than(self, other: Self) -> bool {
        self.rank() < other.rank()
    }

    /// The lower of this mode and `ceiling`.
    #[must_use]
    pub fn capped_by(self, ceiling: Self) -> Self {
        if self.is_lower_than(ceiling) {
            self
        } else {
            ceiling
        }
    }

    /// Whether a guard in this mode must say nothing and refuse nothing.
    ///
    /// Guards test this, not `== Mode::Off`: a comparison with `Off` alone lets
    /// [`Mode::Observe`] fall through to the branch that advises.
    #[must_use]
    pub const fn is_silent(self) -> bool {
        matches!(self, Self::Off | Self::Observe)
    }

    const fn rank(self) -> u8 {
        match self {
            Self::Off => 0,
            Self::Observe => 1,
            Self::Advise => 2,
            Self::Enforce => 3,
        }
    }

    /// The lowercase name, matching the `[yupana.policy] mode` config value.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Off => "off",
            Mode::Observe => "observe",
            Mode::Advise => "advise",
            Mode::Enforce => "enforce",
        }
    }
}

impl std::fmt::Display for Mode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}
