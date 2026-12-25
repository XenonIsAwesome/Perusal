//! The headless session layer. Everything the desktop app and the CLI both do (open a review, submit it, act on threads, read
//! settings and tokens, list reviews, ask an agent for a filter) lives here as plain blocking functions.
//!
//! Rules: no GPUI, no printing, no process exit. Failures come back as the typed [`Error`]; a front end maps `Error::kind()`
//! to an exit code or a toast. Front ends that want side information (avatars) install an [`Observer`].
pub mod accounts;
pub mod ai;
pub mod cache;
pub mod ci;
pub mod config;
pub mod doctor;
mod drafts;
mod error;
mod gen;
pub mod grouping;
pub mod index;
pub mod keys;
pub mod local;
mod model;
pub mod mr_list;
mod observe;
mod paths;
mod preset_edits;
pub mod reading;
mod remote;
pub mod remote_review;
pub mod reviews;
pub mod select;
pub mod submit;
pub mod summary;
mod system;
pub mod themes;
pub mod threads;
pub mod watch;

pub use drafts::{
    glob_match, parse_import, parse_lines, with_suggestion, DiffIndex, ImportError, Placement,
    Severity,
};
pub use error::{Error, ErrorKind, Result};
pub use gen::run_gen;
pub use model::{project_of, project_presets, toggle_presets_menu, Model, Moved};
pub use observe::{set_observer, Observer};
pub use paths::*;
pub use preset_edits::*;
pub use remote::*;
pub use system::*;
