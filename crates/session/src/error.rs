//! The typed error of every session function. A front end maps `kind()` to an exit code or a message; the desktop app shows `Display`.
use perusal_providers::{Error as HostError, Published};

/// The coarse class of a failure. `code()` is the stable machine name (the CLI maps it to an exit code).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    InvalidInput,
    NotFound,
    AuthRequired,
    Offline,
    RateLimited,
    HeadMoved,
    HostRefused,
    ApprovalRefused,
    Internal,
}

impl ErrorKind {
    pub fn code(self) -> &'static str {
        match self {
            ErrorKind::InvalidInput => "invalid_input",
            ErrorKind::NotFound => "not_found",
            ErrorKind::AuthRequired => "auth_required",
            ErrorKind::Offline => "offline",
            ErrorKind::RateLimited => "rate_limited",
            ErrorKind::HeadMoved => "head_moved",
            ErrorKind::HostRefused => "host_refused",
            ErrorKind::ApprovalRefused => "approval_refused",
            ErrorKind::Internal => "internal",
        }
    }
}

/// A failure, already worded for the user. `Display` is the message only (no kind prefix).
#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    /// The caller passed something unusable (bad URL, not a git repository, empty request).
    InvalidInput(String),
    /// The thing asked for does not exist (a program, a review, a login).
    NotFound(String),
    /// A token is missing or the host rejected it. `host` says which one to sign in to.
    AuthRequired { host: String, why: String },
    /// The host or network could not be reached.
    Offline(String),
    /// The host asked us to slow down; `retry_after` is in seconds when it said.
    RateLimited {
        retry_after: Option<u64>,
        message: String,
    },
    /// The request moved to a newer head than the one the action was made for.
    HeadMoved(String),
    /// The host answered and refused (validation, permissions, unsupported action).
    HostRefused(String),
    /// GitLab refused the approval after the review's comments were published: submitting again would post them twice.
    ApprovalRefused(String),
    /// Part of a review is posted and the rest is not: `published` says which part, so its drafts are not sent twice.
    PartlyPosted {
        published: Published,
        message: String,
    },
    /// Anything else: disk, database, git, agent failures.
    Internal(String),
}

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    pub fn kind(&self) -> ErrorKind {
        match self {
            Error::InvalidInput(_) => ErrorKind::InvalidInput,
            Error::NotFound(_) => ErrorKind::NotFound,
            Error::AuthRequired { .. } => ErrorKind::AuthRequired,
            Error::Offline(_) => ErrorKind::Offline,
            Error::RateLimited { .. } => ErrorKind::RateLimited,
            Error::HeadMoved(_) => ErrorKind::HeadMoved,
            Error::HostRefused(_) | Error::PartlyPosted { .. } => ErrorKind::HostRefused,
            Error::ApprovalRefused(_) => ErrorKind::ApprovalRefused,
            Error::Internal(_) => ErrorKind::Internal,
        }
    }
    pub fn message(&self) -> String {
        self.to_string()
    }
    /// Maps a host error. `host` names the account to blame for a rejected token.
    pub fn from_host(e: HostError, host: &str) -> Error {
        match e {
            HostError::Unauthorized => Error::AuthRequired {
                host: host.into(),
                why: "the host rejected the token".into(),
            },
            HostError::RateLimited(s) => Error::RateLimited {
                retry_after: s,
                message: HostError::RateLimited(s).to_string(),
            },
            HostError::Offline(m) => Error::Offline(format!("offline or unreachable: {m}")),
            HostError::Unsupported(w) => Error::HostRefused(HostError::Unsupported(w).to_string()),
            HostError::Partial { published, cause } => Error::PartlyPosted {
                published,
                message: cause,
            },
            HostError::Http(404, b) => Error::NotFound(format!("http 404: {b}")),
            e @ HostError::Http(401, _) => Error::AuthRequired {
                host: host.into(),
                why: e.to_string(),
            },
            HostError::Http(c @ 502..=504, b) => Error::Offline(format!("http {c}: {b}")),
            other => Error::HostRefused(other.to_string()),
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Error::InvalidInput(m)
            | Error::NotFound(m)
            | Error::Offline(m)
            | Error::HeadMoved(m)
            | Error::HostRefused(m)
            | Error::ApprovalRefused(m)
            | Error::Internal(m) => write!(f, "{m}"),
            Error::AuthRequired { why, .. } => write!(f, "{why}"),
            Error::RateLimited { message, .. } | Error::PartlyPosted { message, .. } => {
                write!(f, "{message}")
            }
        }
    }
}
impl std::error::Error for Error {}

/// Plain strings from the lower crates (git, store, parsers) are internal failures unless the caller says better.
impl From<String> for Error {
    fn from(s: String) -> Self {
        Error::Internal(s)
    }
}
impl From<&str> for Error {
    fn from(s: &str) -> Self {
        Error::Internal(s.into())
    }
}
impl From<Error> for String {
    fn from(e: Error) -> String {
        e.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn host_errors_map_to_kinds() {
        let k = |e| Error::from_host(e, "h").kind().code();
        assert_eq!(k(HostError::Unauthorized), "auth_required");
        assert_eq!(k(HostError::RateLimited(Some(3))), "rate_limited");
        assert_eq!(k(HostError::Offline("x".into())), "offline");
        assert_eq!(k(HostError::Http(404, "x".into())), "not_found");
        assert_eq!(k(HostError::Http(422, "x".into())), "host_refused");
        assert_eq!(k(HostError::Http(503, "x".into())), "offline");
        assert_eq!(k(HostError::Unsupported("x")), "host_refused");
    }
    #[test]
    fn display_is_the_message() {
        assert_eq!(
            Error::AuthRequired {
                host: "h".into(),
                why: "nope".into()
            }
            .to_string(),
            "nope"
        );
        assert_eq!(Error::from("boom").kind(), ErrorKind::Internal);
    }
}
