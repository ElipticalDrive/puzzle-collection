//! The test of [`crate::Puzzle::adjust`] that puzzles with a capped parameter share.

use crate::{Params, find, generate, normalize};

/// `same` are parameters within the cap with the FNV-1a of their board for the
/// seed `cap`; `over` pairs a text over the cap with the capped one.
pub fn check(id: &str, same: &[(&str, u64)], over: &[(&str, &str)]) {
    let spec = find(id).unwrap().params();
    let full = |p: &str| Params::parse(spec, p).unwrap().encode();
    for &(params, want) in same {
        let desc = generate(id, params, "cap").unwrap();
        let got = desc.iter().fold(0xcbf29ce484222325u64, |h, &b| (h ^ b as u64).wrapping_mul(0x100000001b3));
        assert_eq!(got, want, "{id} {params}");
        assert_eq!(normalize(id, params).unwrap(), full(params), "{id} {params} is within the cap");
    }
    for &(text, capped) in over {
        let shown = normalize(id, text).unwrap();
        assert_eq!(shown, full(capped), "{id} {text}");
        assert_eq!(normalize(id, &shown).unwrap(), shown, "{id} {text}");
        generate(id, &shown, "cap").unwrap();
    }
}
