//! AI generation of filters, sorts and grouping rules, as the desktop app's "Generate with AI" buttons call it.
use crate::ai::{self, AgentSpec, AiError};
use crate::{Error, Result};

/// Asks the configured agent to write a filter, sort or grouping rule (blocking; run it on a background thread).
/// The answer is validated with the real parsers before it is returned: `[expr]` or `[label, pattern]`.
pub fn run_gen(
    s: &perusal_app::settings::Settings,
    kind: perusal_agents::GenKind,
    request: &str,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<Vec<String>> {
    let spec = AgentSpec::from_settings(s, None, None, None)?;
    let timeout = Some(std::time::Duration::from_secs(180));
    ai::generate(&spec, kind, request, timeout, cancel, &mut |_| {}).map_err(|e| match e {
        AiError::Invalid(m) => Error::InvalidInput(m),
        AiError::Missing(p) => Error::NotFound(format!(
            "`{p}` was not found on your PATH. Install it or pick another agent in Settings."
        )),
        other => Error::Internal(other.to_string()),
    })
}
