//! What the user did, for the tests: `tests/everything.rs` presses all there is and wants to know what came of it. The
//! program itself writes nothing down.

#[cfg(feature = "shots")]
thread_local! {
    static HEARD: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(feature = "shots")]
pub fn note(what: impl FnOnce() -> String) {
    HEARD.with(|h| h.borrow_mut().push(what()));
}

#[cfg(not(feature = "shots"))]
pub fn note(_what: impl FnOnce() -> String) {}

/// All since the last time.
#[cfg(feature = "shots")]
#[must_use]
pub fn take() -> Vec<String> {
    HEARD.with(std::cell::RefCell::take)
}
