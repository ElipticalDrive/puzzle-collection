//! A count of the work done, so a test can bound how much a generator or a
//! move does without looking at the clock. Outside a test build `tick` is
//! empty: nothing is counted in the game or in WebAssembly.

#[cfg(test)]
thread_local!(static DONE: std::cell::Cell<u64> = const { std::cell::Cell::new(0) });

/// `n` more units of work (cells visited, items looked at) on this thread.
#[inline(always)]
pub(crate) fn tick(n: usize) {
    #[cfg(test)]
    DONE.with(|d| d.set(d.get() + n as u64));
    #[cfg(not(test))]
    let _ = n;
}

/// What `f` returns and the work it ticked.
#[cfg(test)]
pub(crate) fn counted<T>(f: impl FnOnce() -> T) -> (T, u64) {
    let before = DONE.with(|d| d.get());
    let out = f();
    (out, DONE.with(|d| d.get()) - before)
}

/// Fails unless some work was counted and it is at most `per` units for each
/// of `of` cells (or other things the work should grow with).
#[cfg(test)]
#[track_caller]
pub(crate) fn within(done: u64, per: u64, of: usize) {
    let each = done as f64 / of as f64;
    println!("{done} units of work, {each:.2} for each of {of}");
    assert!(done > 0, "nothing was counted");
    assert!(done <= per * of as u64, "{done} units of work, {each:.2} for each of {of}; at most {per}");
}
