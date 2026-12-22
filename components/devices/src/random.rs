/// Where codes and tokens come from. Tests give one of their own.
pub trait Random: Send {
    fn fill(&mut self, bytes: &mut [u8]);
}

/// The operating system's cryptographically secure generator.
#[derive(Debug, Clone, Copy, Default)]
pub struct OsRandom;

impl Random for OsRandom {
    fn fill(&mut self, bytes: &mut [u8]) {
        // On Linux this only fails before the kernel has entropy at boot, and getrandom
        // waits for that; a code or key without randomness must never be made.
        getrandom::fill(bytes).expect("the operating system gives random bytes");
    }
}
