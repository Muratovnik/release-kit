//! The exposure scan: what in a published tree must not be published.

use crate::rules::{DECLARED_NAME, MACHINE_OBSERVATION, OWNER_WORKFLOW, PERSONAL_DATA};

pub mod archive;
pub mod baseline;
pub mod commit;
pub mod declarations;
pub mod history;
pub mod hosted_ci;
pub mod index;
pub mod payload;
pub mod published;
pub mod push;
pub mod release_files;
pub mod scan;

/// A PNG that carries text or EXIF metadata chunks, or whose chunks are cut short.
pub const PNG_METADATA: &str = "png-metadata";
pub const PROVENANCE_MISSING: &str = "provenance-missing";
pub const PROVENANCE_CONFLICT: &str = "provenance-conflict";
pub const MACHINE_DERIVED: &str = "machine-derived";
/// Content the tree only points at, or holds in a form the audit cannot read.
pub const EXTERNAL_CONTENT: &str = "external-content";
/// Another repository's history: a submodule or an embedded Git bundle.
pub const EXTERNAL_REPOSITORY: &str = "external-repository";
/// An archive the audit could not inspect within its limits.
pub const ARCHIVE_LIMIT: &str = "archive-limit";

/// The kinds the owner's private policy declares. They apply to an excluded path too:
/// an exclusion is for fixtures of the public rules, never a way around the owner's.
pub const OWNER_PRIVACY_KINDS: [&str; 4] = [
    DECLARED_NAME,
    OWNER_WORKFLOW,
    PERSONAL_DATA,
    MACHINE_OBSERVATION,
];

/// The kinds no baseline accepts: the owner's privacy, and content the audit could not
/// see, which no record can vouch for.
pub const UNSUPPRESSIBLE_KINDS: [&str; 7] = [
    DECLARED_NAME,
    OWNER_WORKFLOW,
    PERSONAL_DATA,
    MACHINE_OBSERVATION,
    ARCHIVE_LIMIT,
    EXTERNAL_CONTENT,
    EXTERNAL_REPOSITORY,
];
