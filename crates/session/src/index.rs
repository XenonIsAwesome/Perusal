//! The per-file stats of a review, cached in the database. Reading them from git costs two diffs of the whole range (most
//! of a second at 10,000 files), and every command line call is a new process. A base and a head are commit ids, so the
//! entry for them never goes stale; it is replaced when either moves and deleted with the review.
use crate::{Error, Result};
use perusal_core::store::Store;
use perusal_diff::FileStat;
use std::path::Path;

/// The stats of `base...head` in `repo`, from the cache when it holds them. The second value is what to
/// [`save`] once the review has its row (`None` on a cache hit).
pub fn load(
    store: &Store,
    review: Option<i64>,
    repo: &Path,
    base: &str,
    head: &str,
) -> Result<(Vec<FileStat>, Option<String>)> {
    // a cache that cannot be read is only a slower call
    let cached = review
        .and_then(|r| store.file_index(r, base, head).ok().flatten())
        .and_then(|t| perusal_diff::decode_index(&t));
    if let Some(files) = cached {
        return Ok((files, None));
    }
    let files = perusal_diff::index_range(repo, base, head)
        .map_err(|e| Error::Internal(format!("cannot read the diff: {e}")))?;
    let text = perusal_diff::encode_index(&files);
    Ok((files, text))
}

/// Keeps what [`load`] read. A database that cannot be written leaves the next call to read git again.
pub fn save(store: &Store, review: i64, base: &str, head: &str, text: Option<String>) {
    if let Some(t) = text {
        let _ = store.save_file_index(review, base, head, &t);
    }
}
