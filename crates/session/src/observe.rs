//! Optional hook for a front end that wants to see what the host told us (the desktop app learns avatars from it).
//! The session functions call it after a successful fetch; with no observer set (the CLI) nothing happens.
use perusal_providers::{Kind, MrInfo, RemoteMr, Thread};
use std::sync::OnceLock;

pub trait Observer: Send + Sync {
    fn learn_info(&self, _kind: &Kind, _host: &str, _info: &MrInfo) {}
    fn learn_threads(&self, _kind: &Kind, _host: &str, _threads: &[Thread]) {}
    fn learn_mrs(&self, _mrs: &[RemoteMr]) {}
    fn set_me(&self, _host: &str, _login: &str) {}
}

static OBSERVER: OnceLock<Box<dyn Observer>> = OnceLock::new();

/// Installs the process-wide observer. Only the first call counts; returns false when one was already set.
pub fn set_observer(o: Box<dyn Observer>) -> bool {
    OBSERVER.set(o).is_ok()
}
pub(crate) fn observer() -> Option<&'static dyn Observer> {
    OBSERVER.get().map(|b| b.as_ref())
}
