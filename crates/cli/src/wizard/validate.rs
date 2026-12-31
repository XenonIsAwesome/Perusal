//! Live validation, by value type. Every typed clap parser is checked as is; [`VALIDATORS`] adds checks for values that are
//! plain strings to clap. Another task registers one by adding a line: `("VALUE_NAME", |arg_id, value| ...)`.
use super::prompt::Validator;
use clap::{Arg, Command};
use std::sync::Arc;

type Check = fn(&str, &str) -> Result<(), String>;

pub const VALIDATORS: &[(&str, Check)] = &[("EXPR", expression), ("A-B", line_range)];

fn expression(id: &str, v: &str) -> Result<(), String> {
    let r = if id == "sort" {
        perusal_filter::check_sort(v)
    } else {
        perusal_filter::check_filter(v)
    };
    r.map_err(|e| e.message)
}

fn line_range(_: &str, v: &str) -> Result<(), String> {
    let ok = v
        .split_once('-')
        .and_then(|(a, b)| Some((a.parse::<u32>().ok()?, b.parse::<u32>().ok()?)))
        .is_some_and(|(a, b)| a >= 1 && b >= a);
    ok.then_some(())
        .ok_or_else(|| "write a range of lines such as 88-92".into())
}

/// The check for one value of `arg`.
pub fn validator(arg: &Arg) -> Validator {
    let id = arg.get_id().as_str().to_string();
    let registered = arg.get_value_names().and_then(|n| n.first()).and_then(|n| {
        VALIDATORS
            .iter()
            .find(|(k, _)| *k == n.as_str())
            .map(|(_, c)| *c)
    });
    // a command with only this value's parser, so clap's own messages are the ones shown
    let parser = Command::new("value").no_binary_name(true).arg(
        Arg::new("v")
            .value_parser(arg.get_value_parser().clone())
            .allow_hyphen_values(true),
    );
    Arc::new(move |v: &str| {
        if let Err(e) = parser.clone().try_get_matches_from([v]) {
            let text = e.render().to_string();
            let first = text.lines().next().unwrap_or("invalid value");
            let first = first.trim_start_matches("error: ");
            return Err(first.replace(" for '[v]'", ""));
        }
        registered.map_or(Ok(()), |c| c(&id, v))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_parsers_and_registered_checks_both_apply() {
        let n = validator(
            &Arg::new("line")
                .value_name("N")
                .value_parser(clap::value_parser!(u32).range(1..)),
        );
        assert!(n("4").is_ok());
        assert!(n("0").unwrap_err().contains('0'));
        assert!(n("x").is_err());
        let f = validator(&Arg::new("filter").value_name("EXPR"));
        assert!(f("additions > 1").is_ok());
        assert!(f("bogus >").unwrap_err().contains("bogus"));
        let s = validator(&Arg::new("sort").value_name("EXPR"));
        assert!(s("additions desc, name").is_ok());
        let r = validator(&Arg::new("lines").value_name("A-B"));
        assert!(r("8-9").is_ok() && r("9-8").is_err());
    }
}
