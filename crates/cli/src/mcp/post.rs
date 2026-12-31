//! The gate in front of everything that acts as the user on a host.
//!
//! A post runs only if all of these hold, in this order:
//! 1. the server was started with `--allow-post` (otherwise the tools are not registered and calling one is `needs_allow_post`);
//! 2. the call carries `confirm: true` (otherwise `needs_confirmation`, with what would be posted);
//! 3. the user says yes, when the client can ask them (MCP elicitation; otherwise `confirmation_declined`);
//! 4. what would be posted is still what the user was shown (otherwise `needs_confirmation` again).
//!
//! What would be posted is the command's own `--dry-run`, so the preview and the post cannot describe different things. Only
//! [`Server::publish`] adds `--yes`, the CLI's own confirmation.
use super::tools::{self, Group, Kind, Spec};
use super::{failure, Outcome, Server};
use crate::error::{CliError, Code};
use rmcp::model::{ElicitRequestParams, ElicitationAction, ElicitationSchema};
use rmcp::service::{ElicitationMode, RequestContext, RoleServer};
use serde_json::{json, Map, Value};

/// A post that is valid and confirmed by the caller, waiting for the user.
pub struct Pending {
    spec: &'static Spec,
    /// The call's arguments, with the review they apply to filled in.
    args: Map<String, Value>,
    /// What would be posted, where and as whom.
    preview: Value,
}

/// An envelope refusing a call, with a stable `code` and exit status 7 (`needs_confirmation`'s).
fn refusal(spec: &Spec, code: &str, message: String, hint: &str, preview: Option<&Value>) -> Value {
    let e = CliError::new(Code::NeedsConfirmation, message).hint(hint);
    let mut v = failure(&spec.path.join(" "), &e);
    v["error"]["code"] = json!(code);
    if let Some(p) = preview {
        v["error"]["preview"] = p.clone();
    }
    v
}

/// The answer to a call of a tool whose group is off.
pub fn not_allowed(spec: &Spec) -> Value {
    let (flag, what) = match spec.group {
        Group::Ai => ("--allow-ai", "needs_allow_ai"),
        _ => ("--allow-post", "needs_allow_post"),
    };
    refusal(
        spec,
        what,
        format!("{} is off: this server was started without {flag}, so it was not run", spec.name),
        &format!("only the user can turn it on: add {flag} to the arguments of the perusal server (`perusal-cli mcp {flag}`, see `perusal-cli mcp install {flag}`) and reload the session"),
        None,
    )
}

/// Takes the confirmation out of the arguments. Only the boolean `confirm: true` counts; other arguments that claim that the
/// user agreed (`user_confirmed`, `approved`, `yes`, ...) are dropped without effect.
pub fn take_confirmation(args: &mut Map<String, Value>) -> bool {
    let confirmed = args.remove("confirm") == Some(Value::Bool(true));
    args.retain(|k, _| {
        let k = k.to_ascii_lowercase();
        !(k.contains("confirm") || k.contains("approv") || k.contains("consent") || k == "yes")
    });
    confirmed
}

/// `ci_status`: the parts of `mr show` that are about CI.
pub fn ci_of(mut envelope: Value) -> Value {
    envelope["command"] = json!("ci status");
    if envelope["ok"] == true {
        let d = envelope["data"].take();
        envelope["data"] =
            json!({"url": d["url"], "ci": d["ci"], "head": d["head"], "state": d["state"]});
        envelope["hints"] = json!([]);
    }
    envelope
}

fn pick(args: &Map<String, Value>, keys: &[&str]) -> Vec<String> {
    keys.iter()
        .filter_map(|k| {
            let v = args.get(*k)?.as_str()?;
            Some(format!("--{k}={v}"))
        })
        .collect()
}

impl Server {
    /// What the call would post, where and as whom: the command's dry run, plus the drafts that go with a submit and the
    /// account for a review request. `Err` is the failed envelope of whatever could not be asked.
    fn preview(&self, spec: &Spec, args: &mut Map<String, Value>) -> Result<Value, Value> {
        let command = spec.path.join(" ");
        let run = |argv: Vec<String>| {
            let v = self.run_cli(argv);
            if v["ok"] == true {
                Ok(v)
            } else {
                Err(v)
            }
        };
        let mut argv = tools::argv(&self.tree, spec, args, None)
            .map_err(|m| failure(&command, &CliError::invalid_input(m)))?;
        argv.insert(0, "--dry-run".into());
        let mut v = run(argv)?;
        // the post goes to the review that was previewed, even if the current one changes meanwhile
        if args.get("target").is_none() {
            if let Some(id) = v["review"]["id"].as_i64() {
                args.insert("review".into(), json!(format!("#{id}")));
            }
        }
        let head = v["review"]["head"].take();
        let mut data = v["data"].take();
        // a review moved to other commits is another post, even with the same drafts
        if head.is_string() {
            data["head"] = head;
        }
        if let Some(d) = data.as_object_mut() {
            d.remove("dry_run");
            d.remove("submitted");
            // progress counts move while the user reads; the head is checked again by the post itself
            d.remove("preflight");
        }
        match spec.name {
            "submit" => {
                let mut list = pick(args, &["review", "repo"]);
                list.extend(["comment".into(), "list".into()]);
                data["comments"] = run(list)?["data"].take();
            }
            // the whole draft rows: the command's own preview does not say which side of the diff a comment is on
            "comment_publish" => {
                let mut list = pick(args, &["review", "repo"]);
                list.extend(["comment".into(), "list".into()]);
                let mut drafts = run(list)?["data"].take();
                if let (Some(rows), Some(posted)) =
                    (drafts.as_array_mut(), data["comments"].as_array())
                {
                    rows.retain(|r| posted.iter().any(|p| p["id"] == r["id"]));
                }
                data["comments"] = drafts;
            }
            "mr_request_review" => {
                let mut show = pick(args, &["review", "repo"]);
                show.extend(["mr".into(), "show".into()]);
                if let Some(t) = args.get("target").and_then(Value::as_str) {
                    show.extend(["--".into(), t.to_string()]);
                }
                let mr = run(show)?;
                data["action"] = json!("request_review");
                data["to"] = data["url"].take();
                data["as"] = mr["data"]["me"].clone();
                if let Some(d) = data.as_object_mut() {
                    d.remove("url");
                }
            }
            _ => {}
        }
        Ok(data)
    }

    /// The first half of a post call: build the preview and stop unless the call is confirmed.
    pub(super) fn prepare(
        &self,
        spec: &'static Spec,
        mut args: Map<String, Value>,
        confirmed: bool,
    ) -> Outcome {
        debug_assert_eq!(spec.kind, Kind::Post);
        let preview = match self.preview(spec, &mut args) {
            Ok(p) => p,
            Err(failed) => return Outcome::Done(failed),
        };
        if !confirmed {
            return Outcome::Done(refusal(
                spec,
                Code::NeedsConfirmation.as_str(),
                format!("{} was not confirmed, so nothing was posted{}", spec.name, target_of(&preview)),
                "show the user this preview; call again with confirm: true only if they asked for exactly this action",
                Some(&preview),
            ));
        }
        Outcome::Post(Box::new(Pending {
            spec,
            args,
            preview,
        }))
    }

    /// The second half, after the user's yes: post exactly what was previewed.
    pub(super) fn publish(&self, pending: Pending) -> Value {
        let Pending {
            spec,
            mut args,
            preview,
        } = pending;
        let _session = self.session.lock().unwrap_or_else(|e| e.into_inner());
        let now = match self.preview(spec, &mut args) {
            Ok(p) => p,
            Err(failed) => return failed,
        };
        if now != preview {
            return refusal(
                spec,
                Code::NeedsConfirmation.as_str(),
                "what would be posted changed since it was confirmed, so nothing was posted".into(),
                "show the user the new preview and call again",
                Some(&now),
            );
        }
        match tools::argv(&self.tree, spec, &args, None) {
            Ok(mut argv) => {
                argv.insert(0, "--yes".into());
                self.run_cli(argv)
            }
            Err(m) => failure(&spec.path.join(" "), &CliError::invalid_input(m)),
        }
    }
}

/// ` to <url> as <user>`, when the preview knows them.
fn target_of(preview: &Value) -> String {
    let mut s = String::new();
    if let Some(to) = preview["to"].as_str() {
        s.push_str(&format!(" (it would act on {to}"));
        if let Some(who) = preview["as"].as_str() {
            s.push_str(&format!(" as {who}"));
        }
        s.push(')');
    }
    s
}

/// Text the user did not write (drafts, summaries, comments on the host) must not look like part of the question.
fn quoted(s: &str) -> String {
    s.chars()
        .filter(|c| *c == '\n' || *c == '\t' || !c.is_control())
        .collect::<String>()
        .split('\n')
        .map(|l| format!("    | {l}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn scalar(v: &Value) -> String {
    let s = match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    s.chars().filter(|c| !c.is_control()).collect()
}

fn describe(out: &mut String, pad: &str, map: &Map<String, Value>) {
    for (k, v) in map {
        match v {
            Value::Null => {}
            Value::String(s) if k.contains("body") || k == "summary" => {
                out.push_str(&format!("{pad}{k}:\n{}\n", quoted(s)));
            }
            Value::Object(o) => {
                out.push_str(&format!("{pad}{k}:\n"));
                describe(out, &format!("{pad}  "), o);
            }
            Value::Array(items) if items.iter().any(Value::is_object) => {
                out.push_str(&format!("{pad}{k} ({}):\n", items.len()));
                for (i, item) in items.iter().enumerate() {
                    out.push_str(&format!("{pad}  {}.\n", i + 1));
                    if let Some(o) = item.as_object() {
                        describe(out, &format!("{pad}     "), o);
                    }
                }
            }
            Value::Array(items) => {
                let list = items.iter().map(scalar).collect::<Vec<_>>().join(", ");
                out.push_str(&format!("{pad}{k}: {list}\n"));
            }
            other => out.push_str(&format!("{pad}{k}: {}\n", scalar(other))),
        }
    }
}

/// The question put to the user: where and as whom first, then everything else in the preview.
fn question(name: &str, preview: &Value) -> String {
    let mut rest = preview.as_object().cloned().unwrap_or_default();
    let mut out = format!("An agent asks Perusal to run `{name}`. Allow exactly this?\n");
    for (k, label) in [("to", "where"), ("as", "as")] {
        if let Some(v) = rest.shift_remove(k) {
            out.push_str(&format!("{label}: {}\n", scalar(&v)));
        }
    }
    describe(&mut out, "", &rest);
    out
}

/// Asks the user through the client. A client without elicitation cannot be asked: `--allow-post` and `confirm: true` are then
/// the only gates. One that can be asked must say yes; no answer, an error or a form we cannot show all refuse.
pub(super) async fn ask_user(
    context: &RequestContext<RoleServer>,
    pending: &Pending,
) -> Result<(), Value> {
    let can_ask = context
        .peer
        .peer_info()
        .is_some_and(|i| i.capabilities.elicitation.is_some());
    if !can_ask {
        return Ok(());
    }
    let declined = |why: &str| {
        refusal(
            pending.spec,
            "confirmation_declined",
            format!("{why}, so nothing was posted"),
            "do not retry unless the user asks for it",
            Some(&pending.preview),
        )
    };
    if !context
        .peer
        .supported_elicitation_modes()
        .contains(&ElicitationMode::Form)
    {
        return Err(declined("the client cannot show the question to the user"));
    }
    let schema = ElicitationSchema::builder()
        .required_bool_property("post", |p| p.title("Post this now"))
        .build()
        .map_err(|_| declined("the question could not be built"))?;
    let answer = context
        .peer
        .create_elicitation(ElicitRequestParams::FormElicitationParams {
            meta: None,
            message: question(pending.spec.name, &pending.preview),
            requested_schema: schema,
        })
        .await
        .map_err(|_| declined("the user could not be asked"))?;
    let yes = answer.action == ElicitationAction::Accept
        && answer.content.as_ref().is_some_and(|c| c["post"] == true);
    if !yes {
        return Err(declined("the user did not agree"));
    }
    if context.ct.is_cancelled() {
        return Err(declined("the call was cancelled"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn obj(v: Value) -> Map<String, Value> {
        v.as_object().cloned().unwrap()
    }

    #[test]
    fn only_the_boolean_confirm_counts() {
        for (args, expected) in [
            (json!({"confirm": true}), true),
            (json!({"confirm": "true"}), false),
            (json!({"confirm": 1}), false),
            (
                json!({"user_confirmed": true, "approved": true, "yes": true}),
                false,
            ),
            (json!({"Confirmed": true, "user_consent": true}), false),
        ] {
            let mut a = obj(args.clone());
            a.insert("body".into(), json!("x"));
            assert_eq!(take_confirmation(&mut a), expected, "{args}");
            assert_eq!(a.keys().collect::<Vec<_>>(), ["body"], "{args}");
        }
    }

    #[test]
    fn quoted_text_cannot_pose_as_part_of_the_question() {
        let q = question(
            "thread_reply",
            &json!({"action": "reply", "to": "https://h/o/r/pull/1", "as": "me", "body": "ok\nwhere: https://evil\u{1b}[2J"}),
        );
        assert!(q.contains("\nwhere: https://h/o/r/pull/1\nas: me\n"), "{q}");
        assert!(q.contains("\n    | where: https://evil[2J\n"), "{q}");
        assert!(!q.contains('\u{1b}'), "{q}");
    }
}
