//! File sizes of the stats index, read from git.
use perusal_diff::index_range;
use std::path::Path;

fn git(dir: &Path, args: &[&str]) -> String {
    let o = std::process::Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

#[test]
fn sizes_are_read_from_git_and_a_big_file_is_noisy() {
    let t = std::env::temp_dir().join(format!("perusal-sizes-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&t);
    let d = t.join("up");
    std::fs::create_dir_all(&d).unwrap();
    git(&d, &["init", "-q", "-b", "main"]);
    let big: String = "a,b,c,d,e,f,g,h,i,j\n".repeat(60_000);
    std::fs::write(d.join("events.csv"), &big).unwrap();
    std::fs::write(d.join("gone.txt"), "12345").unwrap();
    std::fs::write(d.join("moved.txt"), "1234567890\n").unwrap();
    git(&d, &["add", "-A"]);
    git(&d, &["commit", "-qm", "base"]);
    let base = git(&d, &["rev-parse", "HEAD"]);
    std::fs::write(d.join("events.csv"), format!("{big}one more\n")).unwrap();
    std::fs::remove_file(d.join("gone.txt")).unwrap();
    git(&d, &["mv", "moved.txt", "renamed.txt"]);
    git(&d, &["add", "-A"]);
    git(&d, &["commit", "-qm", "change"]);
    let head = git(&d, &["rev-parse", "HEAD"]);

    // a partial clone, like the cache of a remote review: a pure rename's blob is not there yet
    git(&d, &["config", "uploadpack.allowFilter", "true"]);
    git(&d, &["config", "uploadpack.allowAnySHA1InWant", "true"]);
    let url = format!("file://{}", d.display());
    git(
        &t,
        &["clone", "-q", "--bare", "--filter=blob:none", &url, "c.git"],
    );

    for repo in [d.clone(), t.join("c.git")] {
        let files = index_range(&repo, &base, &head).unwrap();
        let f = |p: &str| files.iter().find(|f| f.path == p).unwrap();
        assert_eq!(f("events.csv").size, big.len() as u64 + 9);
        assert!(f("events.csv").noisy() && f("events.csv").changed() == 1);
        assert_eq!(f("gone.txt").size, 5);
        assert_eq!(f("renamed.txt").size, 11);
        assert!(!f("gone.txt").noisy());
    }
    let _ = std::fs::remove_dir_all(&t);
}
