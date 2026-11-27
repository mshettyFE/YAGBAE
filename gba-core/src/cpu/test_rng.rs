//! The random number source for all CPU tests.
//!
//! `rng_for(seed, run)` gives a generator that depends only on `(seed, run)`: each run gets its
//! own independent ChaCha8 stream, so a run can be replayed on its own, runs can execute in any
//! order (or in parallel), and changing what one run draws doesn't shift any other run.

use rand::SeedableRng;
pub use rand::{Rng, RngExt};
pub use rand_chacha::ChaCha8Rng;

/// An independent generator for one run: the same `(seed, run)` always gives the same values.
pub fn rng_for(seed: u64, run: u64) -> ChaCha8Rng {
    let mut rng = ChaCha8Rng::seed_from_u64(seed);
    rng.set_stream(run);
    rng
}

/// A generator for tests that don't split their work into runs.
pub fn seeded(seed: u64) -> ChaCha8Rng {
    rng_for(seed, 0)
}
