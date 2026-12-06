//! Prism operations tooling: sealed backups, master-key escrow, database inspection, offline
//! scans and thin admin commands. The `prism-cli` binary is a thin wrapper over these modules.

pub mod api;
pub mod backup;
pub mod inspect;
pub mod keys;
pub mod pg;
pub mod scan;
pub mod seal;
