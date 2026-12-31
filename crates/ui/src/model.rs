//! The headless half of opening reviews, settings, tokens and host calls lives in `perusal-session` (shared with the CLI); this module
//! re-exports it so call sites in the UI stay `model::...`, and holds the one UI-specific piece: feeding what the host says to the avatar cache.
pub use perusal_session::*;

struct AvatarFeed;
impl perusal_session::Observer for AvatarFeed {
    fn learn_info(
        &self,
        kind: &perusal_providers::Kind,
        host: &str,
        info: &perusal_providers::MrInfo,
    ) {
        crate::avatars::learn_info(kind, host, info);
    }
    fn learn_threads(
        &self,
        kind: &perusal_providers::Kind,
        host: &str,
        threads: &[perusal_providers::Thread],
    ) {
        crate::avatars::learn_threads(kind, host, threads);
    }
    fn learn_mrs(&self, mrs: &[perusal_providers::RemoteMr]) {
        crate::avatars::learn_mrs(mrs);
    }
    fn set_me(&self, host: &str, login: &str) {
        crate::avatars::set_me(host, login);
    }
}
/// Connects the session layer to the avatar cache. Call once at startup.
pub fn install_observer() {
    let _ = perusal_session::set_observer(Box::new(AvatarFeed));
}

/// The error of opening a review (a type alias kept so the UI reads as before).
pub type OpenErr = perusal_session::Error;
