//! AI generation of filters, sorts and grouping rules.
use crate::{prompts, Error, Result};

/// Asks the configured agent to write a filter, sort or grouping rule (blocking; run it on a background thread).
/// The answer is validated with the real parsers before it is returned: `[expr]` or `[label, pattern]`.
pub fn run_gen(
    s: &perusal_app::settings::Settings,
    kind: perusal_agents::GenKind,
    request: &str,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<Vec<String>> {
    use perusal_agents::{launch_with, on_path, parse_generated, GenKind, Options};
    if request.trim().is_empty() {
        return Err(Error::InvalidInput("Describe what you want first.".into()));
    }
    let reference = if kind == GenKind::GroupRule {
        String::new()
    } else {
        perusal_filter::reference()
    };
    let prompt = prompts().generate(kind, request.trim(), &reference);
    let l = launch_with(
        &s.agent,
        &s.agent_command,
        &prompt,
        &Options {
            model: s.model.clone(),
            effort: s.effort.clone(),
            path: s.agent_path.clone(),
        },
    )
    .ok_or_else(|| Error::InvalidInput("No agent configured. Choose one in Settings.".into()))?;
    if !on_path(&l.program) {
        return Err(Error::NotFound(format!(
            "`{}` was not found on your PATH. Install it or pick another agent in Settings.",
            l.program
        )));
    }
    let dir = std::env::temp_dir().join("perusal-gen");
    let _ = std::fs::create_dir_all(&dir);
    let out = perusal_agents::run::run_streaming(
        &l,
        &dir,
        &perusal_agents::run::agent_env(),
        std::time::Duration::from_secs(180),
        cancel,
        |_| {},
    )
    .map_err(|e| Error::Internal(e.to_string()))?;
    let v = parse_generated(
        &out,
        match kind {
            GenKind::Filter => &["filter"][..],
            GenKind::Sort => &["sort"],
            GenKind::GroupRule => &["label", "pattern"],
        },
    )
    .map_err(Error::Internal)?;
    match kind {
        GenKind::Filter => {
            perusal_filter::compile(&v[0]).map_err(|e| {
                Error::Internal(format!("The agent wrote an invalid filter ({e}): {}", v[0]))
            })?;
        }
        GenKind::Sort => {
            for (e, _) in perusal_filter::parse_tiers(&v[0]) {
                perusal_filter::compile(&e).map_err(|er| {
                    Error::Internal(format!("The agent wrote an invalid sort ({er}): {}", v[0]))
                })?;
            }
        }
        GenKind::GroupRule => perusal_diff::rules::validate_pattern(&v[1])
            .map_err(|e| Error::Internal(format!("The agent wrote an invalid rule: {e}")))?,
    }
    Ok(v)
}
