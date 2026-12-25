//! Typed CLI errors. Every failure a command can report is a [`CliError`] with a stable `code`, an exit status and an
//! optional hint naming the next command to run. Nothing in the CLI prints a Rust `Debug` dump.
use std::fmt;

/// Stable error codes (the `error.code` of the JSON envelope). Adding one is fine; renaming or re-mapping one is a schema change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Code {
    InvalidInput,
    NeedsTerminal,
    NotFound,
    AuthRequired,
    Offline,
    RateLimited,
    HeadMoved,
    HostRefused,
    ApprovalRefused,
    NeedsConfirmation,
    AgentMissing,
    AgentFailed,
    Empty,
    CiFailed,
    Timeout,
    Internal,
    /// A command group that exists in the command tree but is not built yet (exit 1, like `internal`).
    NotImplemented,
}

impl Code {
    pub const ALL: [Code; 17] = [
        Code::InvalidInput,
        Code::NeedsTerminal,
        Code::NotFound,
        Code::AuthRequired,
        Code::Offline,
        Code::RateLimited,
        Code::HeadMoved,
        Code::HostRefused,
        Code::ApprovalRefused,
        Code::NeedsConfirmation,
        Code::AgentMissing,
        Code::AgentFailed,
        Code::Empty,
        Code::CiFailed,
        Code::Timeout,
        Code::Internal,
        Code::NotImplemented,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Code::InvalidInput => "invalid_input",
            Code::NeedsTerminal => "needs_terminal",
            Code::NotFound => "not_found",
            Code::AuthRequired => "auth_required",
            Code::Offline => "offline",
            Code::RateLimited => "rate_limited",
            Code::HeadMoved => "head_moved",
            Code::HostRefused => "host_refused",
            Code::ApprovalRefused => "approval_refused",
            Code::NeedsConfirmation => "needs_confirmation",
            Code::AgentMissing => "agent_missing",
            Code::AgentFailed => "agent_failed",
            Code::Empty => "empty",
            Code::CiFailed => "ci_failed",
            Code::Timeout => "timeout",
            Code::Internal => "internal",
            Code::NotImplemented => "not_implemented",
        }
    }

    /// Process exit status for this code (see the exit-code table in the CLI design).
    pub fn exit(self) -> i32 {
        match self {
            Code::Internal | Code::NotImplemented => 1,
            Code::InvalidInput | Code::NeedsTerminal => 2,
            Code::NotFound => 3,
            Code::AuthRequired => 4,
            Code::Offline | Code::RateLimited => 5,
            Code::HeadMoved | Code::HostRefused | Code::ApprovalRefused => 6,
            Code::NeedsConfirmation => 7,
            Code::AgentMissing | Code::AgentFailed => 8,
            Code::Empty => 9,
            Code::CiFailed => 10,
            Code::Timeout => 11,
        }
    }

    /// Whether running the same command again later can succeed without changing anything.
    pub fn retryable(self) -> bool {
        matches!(self, Code::Offline | Code::RateLimited | Code::Timeout)
    }
}

#[derive(Debug, Clone)]
pub struct CliError {
    pub code: Code,
    pub message: String,
    /// The next command to run (or a short sentence), shown as `next:` and as `error.hint`.
    pub hint: Option<String>,
    /// Seconds to wait before retrying (rate limits).
    pub retry_after: Option<u64>,
    /// Which part of a batch input was rejected (`error.item` in JSON): `{"index": 3, ...}`. Only set by commands that take a batch.
    pub item: Option<Box<serde_json::Value>>,
}

pub type CliResult<T = ()> = Result<T, CliError>;

/// Message of the error a closed pipe (`perusal-cli files | head`) produces; the entry point exits 0 quietly on it.
pub const BROKEN_PIPE: &str = "broken pipe";

impl CliError {
    pub fn new(code: Code, message: impl Into<String>) -> Self {
        CliError {
            code,
            message: message.into(),
            hint: None,
            retry_after: None,
            item: None,
        }
    }
    /// Names the rejected item of a batch (`error.item`).
    pub fn item(mut self, item: serde_json::Value) -> Self {
        self.item = Some(Box::new(item));
        self
    }
    pub fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }
    pub fn retry_after(mut self, secs: Option<u64>) -> Self {
        self.retry_after = secs;
        self
    }
    pub fn exit(&self) -> i32 {
        self.code.exit()
    }
    pub fn retryable(&self) -> bool {
        self.code.retryable()
    }

    pub fn invalid_input(m: impl Into<String>) -> Self {
        Self::new(Code::InvalidInput, m)
    }
    pub fn not_found(m: impl Into<String>) -> Self {
        Self::new(Code::NotFound, m)
    }
    pub fn internal(m: impl Into<String>) -> Self {
        Self::new(Code::Internal, m)
    }
    pub fn not_implemented(what: &str) -> Self {
        Self::new(
            Code::NotImplemented,
            format!("`{what}` is not implemented yet"),
        )
        .hint("perusal-cli --help lists what this build can do")
    }
    pub fn needs_terminal(what: &str) -> Self {
        Self::new(
            Code::NeedsTerminal,
            format!("{what} asks questions and needs a terminal"),
        )
        .hint("for scripts and agents use `perusal-cli commands --json` to see every option")
    }
    pub fn offline(what: &str) -> Self {
        Self::new(
            Code::Offline,
            format!("{what} needs the network, but --offline (or PERUSAL_OFFLINE) is set"),
        )
    }
}

impl fmt::Display for CliError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message)
    }
}
impl std::error::Error for CliError {}

impl From<std::io::Error> for CliError {
    fn from(e: std::io::Error) -> Self {
        if e.kind() == std::io::ErrorKind::BrokenPipe {
            return CliError::internal(BROKEN_PIPE);
        }
        let code = if e.kind() == std::io::ErrorKind::NotFound {
            Code::NotFound
        } else {
            Code::Internal
        };
        CliError::new(code, e.to_string())
    }
}
impl From<serde_json::Error> for CliError {
    fn from(e: serde_json::Error) -> Self {
        CliError::internal(format!("json: {e}"))
    }
}
impl From<perusal_providers::Error> for CliError {
    fn from(e: perusal_providers::Error) -> Self {
        use perusal_providers::Error as E;
        match e {
            E::Unauthorized | E::Http(401 | 403, _) => {
                CliError::new(Code::AuthRequired, e.to_string())
                    .hint(perusal_session::accounts::login_hint("<host>"))
            }
            E::RateLimited(s) => CliError::new(Code::RateLimited, e.to_string()).retry_after(s),
            E::Offline(_) => CliError::new(Code::Offline, e.to_string()),
            E::Http(404, _) => CliError::new(Code::NotFound, e.to_string()),
            E::Unsupported(_) | E::Http(..) | E::Partial { .. } => {
                CliError::new(Code::HostRefused, e.to_string())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_code_maps_to_the_documented_exit_status() {
        let table = [
            (Code::Internal, 1),
            (Code::NotImplemented, 1),
            (Code::InvalidInput, 2),
            (Code::NeedsTerminal, 2),
            (Code::NotFound, 3),
            (Code::AuthRequired, 4),
            (Code::Offline, 5),
            (Code::RateLimited, 5),
            (Code::HeadMoved, 6),
            (Code::HostRefused, 6),
            (Code::ApprovalRefused, 6),
            (Code::NeedsConfirmation, 7),
            (Code::AgentMissing, 8),
            (Code::AgentFailed, 8),
            (Code::Empty, 9),
            (Code::CiFailed, 10),
            (Code::Timeout, 11),
        ];
        assert_eq!(table.len(), Code::ALL.len());
        for (c, exit) in table {
            assert_eq!(c.exit(), exit, "{}", c.as_str());
        }
    }

    #[test]
    fn code_names_are_unique_snake_case() {
        let mut names: Vec<_> = Code::ALL.iter().map(|c| c.as_str()).collect();
        assert!(names
            .iter()
            .all(|n| n.chars().all(|c| c.is_ascii_lowercase() || c == '_')));
        names.sort();
        names.dedup();
        assert_eq!(names.len(), Code::ALL.len());
    }

    #[test]
    fn only_transient_failures_are_retryable() {
        let r: Vec<_> = Code::ALL
            .iter()
            .filter(|c| c.retryable())
            .map(|c| c.as_str())
            .collect();
        assert_eq!(r, ["offline", "rate_limited", "timeout"]);
    }

    #[test]
    fn provider_errors_keep_their_meaning() {
        use perusal_providers::Error as E;
        assert_eq!(CliError::from(E::Unauthorized).code, Code::AuthRequired);
        assert_eq!(
            CliError::from(E::Http(404, "x".into())).code,
            Code::NotFound
        );
        assert_eq!(
            CliError::from(E::Http(500, "x".into())).code,
            Code::HostRefused
        );
        let r = CliError::from(E::RateLimited(Some(42)));
        assert_eq!((r.code, r.retry_after), (Code::RateLimited, Some(42)));
        assert_eq!(CliError::from(E::Offline("down".into())).exit(), 5);
    }
}
