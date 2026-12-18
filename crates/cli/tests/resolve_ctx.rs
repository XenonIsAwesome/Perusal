//! The target resolver wired to the real world: `-C`, the git work tree, the saved current review. (The pure rules are unit tested in
//! `src/target.rs`; no command calls the resolver yet, so this drives `Ctx::resolve_target` directly.)
mod common;
use common::{gen_repo, git};
use perusal_cli::app::root;
use perusal_cli::ctx::{Ctx, Tty};
use perusal_cli::error::Code;
use perusal_cli::globals::Globals;
use perusal_cli::output::{buffered, Options};
use perusal_cli::state::CliState;
use perusal_cli::target::{Origin, Target};
use std::path::Path;

fn ctx(args: &[&str]) -> Ctx {
    let m = root()
        .try_get_matches_from(
            std::iter::once("perusal-cli")
                .chain(args.iter().copied())
                .chain(["version"]),
        )
        .unwrap();
    let (out, _, _) = buffered(Options::default(), "version");
    Ctx::new(Globals::from_matches(&m), out, Tty::default())
}

fn p(p: &Path) -> &str {
    p.to_str().unwrap()
}

#[test]
fn inside_a_repository_the_checked_out_branch_is_the_target() {
    let h = tempfile::tempdir().unwrap();
    let repo = gen_repo(h.path(), 2); // leaves `feature` checked out
    std::fs::create_dir(repo.join("sub")).unwrap();
    let mut c = ctx(&["--home", p(h.path()), "-C", p(&repo.join("sub"))]);
    let r = c.resolve_target().unwrap();
    assert_eq!(r.origin, Origin::Cwd);
    let Target::Local { repo: dir, branch } = r.target else {
        panic!("{:?}", r.target)
    };
    assert_eq!(
        dir.unwrap().canonicalize().unwrap(),
        repo.canonicalize().unwrap(),
        "the top of the work tree, not the subfolder"
    );
    assert_eq!(branch.as_deref(), Some("feature"));
}

#[test]
fn colon_branch_uses_dash_c_and_ignores_the_checked_out_branch() {
    let h = tempfile::tempdir().unwrap();
    let repo = gen_repo(h.path(), 2);
    git(&repo, &["checkout", "-q", "main"]);
    let mut c = ctx(&["--home", p(h.path()), "-C", p(&repo), "-r", ":feature"]);
    let r = c.resolve_target().unwrap();
    assert_eq!(r.origin, Origin::Flag);
    let Target::Local { branch, .. } = r.target else {
        panic!()
    };
    assert_eq!(branch.as_deref(), Some("feature"));
    let mut c = ctx(&["--home", p(h.path()), "-C", p(&repo), "-r", "."]);
    let Target::Local { branch, .. } = c.resolve_target().unwrap().target else {
        panic!()
    };
    assert_eq!(branch.as_deref(), Some("main"));
}

#[test]
fn the_current_review_beats_the_working_directory_but_not_the_flag() {
    let h = tempfile::tempdir().unwrap();
    let repo = gen_repo(h.path(), 2);
    let home = h.path().join("data");
    let db = home.join("perusal.sqlite");
    let mut st = CliState::default();
    st.opened(14, true);
    st.save(&home, &db).unwrap();
    let base = ["--home", p(&home), "-C", p(&repo)];
    assert_eq!(
        ctx(&base).resolve_target().unwrap().target,
        Target::Saved(14)
    );
    assert_eq!(ctx(&base).resolve_target().unwrap().origin, Origin::Current);
    let flagged = [base.as_slice(), &["-r", "@last"]].concat();
    assert_eq!(ctx(&flagged).resolve_target().unwrap().target, Target::Last);
    // another database does not inherit the id
    let other_db = h.path().join("other.sqlite");
    let other = [base.as_slice(), &["--db", p(&other_db)]].concat();
    assert_eq!(ctx(&other).resolve_target().unwrap().origin, Origin::Cwd);
}

#[test]
fn nothing_to_go_on_is_exit_2_with_the_choices() {
    let h = tempfile::tempdir().unwrap();
    let mut c = ctx(&["--home", p(h.path()), "-C", p(h.path())]);
    let e = c.resolve_target().unwrap_err();
    assert_eq!((e.code, e.exit()), (Code::InvalidInput, 2));
    assert!(e.hint.unwrap().contains("github.com/o/r#12"));
}
