//! Ctrl+C, SIGTERM and a closed terminal (SIGHUP) stop a running agent instead of ending the process, for as long as the run
//! lasts. What handled them before is put back afterwards, so a caller in the same process gets them again.
//!
//! This uses `sigaction` directly: a tokio signal listener leaves its handler installed for the life of the process. A tokio
//! listener for these signals must therefore be made before a run, not first during one.
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

const SIGNALS: [libc::c_int; 3] = [libc::SIGINT, libc::SIGTERM, libc::SIGHUP];

static CANCELLED: AtomicBool = AtomicBool::new(false);
/// Runs in progress (MCP can have several) and what to put back when the last one ends.
static RUNS: Mutex<(usize, Vec<(libc::c_int, libc::sigaction)>)> = Mutex::new((0, Vec::new()));
/// The replaced handler and its flags, by position in `SIGNALS`, where the signal handler can read them without a lock.
static PREVIOUS: [(AtomicUsize, AtomicUsize); 3] =
    [const { (AtomicUsize::new(libc::SIG_DFL), AtomicUsize::new(0)) }; 3];

/// Holds the signals until dropped; reads as `true` once one has arrived.
pub struct Cancel(());

impl std::ops::Deref for Cancel {
    type Target = AtomicBool;
    fn deref(&self) -> &AtomicBool {
        &CANCELLED
    }
}

pub fn cancel_on_signal() -> Cancel {
    let mut runs = RUNS.lock().unwrap_or_else(|e| e.into_inner());
    if runs.0 == 0 {
        CANCELLED.store(false, Ordering::SeqCst);
        for (i, &signal) in SIGNALS.iter().enumerate() {
            // SAFETY: zeroed is a valid `sigaction`; `on_signal` only touches atomics and calls the handler it replaced
            unsafe {
                let mut old: libc::sigaction = std::mem::zeroed();
                if libc::sigaction(signal, std::ptr::null(), &mut old) != 0 {
                    continue;
                }
                PREVIOUS[i].0.store(old.sa_sigaction, Ordering::SeqCst);
                PREVIOUS[i].1.store(old.sa_flags as usize, Ordering::SeqCst);
                let mut new: libc::sigaction = std::mem::zeroed();
                new.sa_sigaction = on_signal as *const () as libc::sighandler_t;
                new.sa_flags = libc::SA_SIGINFO | libc::SA_RESTART;
                libc::sigemptyset(&mut new.sa_mask);
                if libc::sigaction(signal, &new, std::ptr::null_mut()) == 0 {
                    runs.1.push((signal, old));
                }
            }
        }
    }
    runs.0 += 1;
    Cancel(())
}

impl Drop for Cancel {
    fn drop(&mut self) {
        let mut runs = RUNS.lock().unwrap_or_else(|e| e.into_inner());
        runs.0 -= 1;
        if runs.0 == 0 {
            for (signal, old) in runs.1.drain(..) {
                // SAFETY: `old` is what `sigaction` reported for this signal
                unsafe { libc::sigaction(signal, &old, std::ptr::null_mut()) };
            }
        }
    }
}

extern "C" fn on_signal(
    signal: libc::c_int,
    info: *mut libc::siginfo_t,
    context: *mut libc::c_void,
) {
    CANCELLED.store(true, Ordering::SeqCst);
    let Some(i) = SIGNALS.iter().position(|&s| s == signal) else {
        return;
    };
    // someone else was listening (the MCP server's exit): pass the signal on
    let handler = PREVIOUS[i].0.load(Ordering::SeqCst);
    if handler == libc::SIG_DFL || handler == libc::SIG_IGN {
        return;
    }
    // SAFETY: a handler that is neither default nor ignore is a function of the form its flags say
    unsafe {
        if PREVIOUS[i].1.load(Ordering::SeqCst) as libc::c_int & libc::SA_SIGINFO != 0 {
            let f: extern "C" fn(libc::c_int, *mut libc::siginfo_t, *mut libc::c_void) =
                std::mem::transmute(handler);
            f(signal, info, context);
        } else {
            let f: extern "C" fn(libc::c_int) = std::mem::transmute(handler);
            f(signal);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    static PASSED_ON: AtomicUsize = AtomicUsize::new(0);
    extern "C" fn earlier(_: libc::c_int) {
        PASSED_ON.fetch_add(1, Ordering::SeqCst);
    }

    fn handler_of(signal: libc::c_int) -> libc::sighandler_t {
        // SAFETY: only reads the current action
        unsafe {
            let mut old: libc::sigaction = std::mem::zeroed();
            libc::sigaction(signal, std::ptr::null(), &mut old);
            old.sa_sigaction
        }
    }

    #[test]
    fn overlapping_runs_share_the_signals_pass_them_on_and_put_them_back() {
        let earlier = earlier as *const () as libc::sighandler_t;
        // SAFETY: the handler only adds to an atomic; no other test in this binary uses SIGHUP
        unsafe { libc::signal(libc::SIGHUP, earlier) };
        let (first, second) = (cancel_on_signal(), cancel_on_signal());
        // SAFETY: a handler is installed for it
        unsafe { libc::raise(libc::SIGHUP) };
        assert!(first.load(Ordering::SeqCst) && second.load(Ordering::SeqCst));
        assert_eq!(PASSED_ON.load(Ordering::SeqCst), 1);
        drop(first);
        assert_ne!(handler_of(libc::SIGHUP), earlier, "a run is still going");
        drop(second);
        assert_eq!(handler_of(libc::SIGHUP), earlier);
        assert!(
            !cancel_on_signal().load(Ordering::SeqCst),
            "a new run starts clear"
        );
        // SAFETY: back to the default
        unsafe { libc::signal(libc::SIGHUP, libc::SIG_DFL) };
    }
}
