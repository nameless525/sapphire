//! The processor's floating-point state: how this thread's sums round, and whether the numbers below
//! `f32::MIN_POSITIVE` count.
//!
//! Each thread has its own, and it's one register: `MXCSR` on x86-64, `FPCR` on arm64. Rust's compiler, glam,
//! [`det`](crate::det) and Jolt all take it to be the default: round to the nearest, ties to even, keep
//! subnormal numbers, trap on nothing. Nothing of ours ever changes it. A library that runs on one of our
//! threads can (an audio plug-in, a driver, a capture tool, a shared object built with `-ffast-math`, whose
//! start-up code turns subnormals off), and if it leaves it changed, every sum after it may differ in its last
//! bits, without a word. [`DefaultFloats`] puts the default back for as long as it lives. Whatever gives the
//! simulation its numbers holds one: the reading of a document, a run's set-up, a zone's load, the building of a
//! collision world, what changes the world between steps, and the step.
//!
//! # What it doesn't set
//!
//! - **arm64's default NaN (`FPCR.DN`).** It would make every NaN a sum gives the same bits, but it isn't the
//!   state Rust assumes, and Rust promises no NaN's bits even in that. The simulation's checksums write one NaN
//!   for all instead.
//! - **The status flags,** which say what sums have met (inexact, underflow) and which nothing of ours reads.
//! - **x86-64's older x87 unit,** which no `f32` or `f64` goes through there.

use std::fmt;
use std::marker::PhantomData;

/// How a thread computes with floats: its control register, without the status flags.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct FloatState(u64);

impl FloatState {
    /// The state a process starts in, and the one Rust assumes.
    pub const DEFAULT: Self = Self(arch::DEFAULT);

    /// States a careless library leaves behind, each with its name, for tests to spoil a thread with. x86-64
    /// has one bit for subnormal results and one for subnormal inputs, where arm64's one does both.
    #[doc(hidden)]
    pub const SPOILED: &[(&str, Self)] = arch::SPOILED;

    /// This thread's state now.
    #[must_use]
    pub fn current() -> Self {
        Self::of(arch::read())
    }

    fn of(register: u64) -> Self {
        Self(register & arch::CONTROL)
    }

    /// Runs `run` with this thread in this state, and puts back what was there, for tests alone.
    ///
    /// # Safety
    ///
    /// There's no way to call this that Rust calls sound. It assumes the default state everywhere, and its page
    /// for `_mm_setcsr` says that changing how sums round, or whether subnormals count, is undefined behaviour at
    /// once, even if it's put back with no float touched in between. A block of assembly must put the register
    /// back before it ends, and this one's whole purpose is not to. In practice it does what a careless library
    /// does, and sums come out otherwise, which is what a test wants of it. It's for tests alone, round calls that
    /// aren't inlined, whose sums the caller can bear to be wrong until something holds a [`DefaultFloats`].
    #[doc(hidden)]
    pub unsafe fn spoil_while<R>(self, run: impl FnOnce() -> R) -> R {
        let _back = PutBack(arch::read());
        // SAFETY: `PutBack` ends it, by a panic too, and the caller answers for what runs in between.
        unsafe { arch::write(self.0) };
        run()
    }
}

/// The register's bits, in hexadecimal: what the processors' manuals name them by.
impl fmt::Debug for FloatState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}({:#x})", arch::REGISTER, self.0)
    }
}

/// While this lives, its thread computes with floats in [`FloatState::DEFAULT`]. Dropping it, by a panic's
/// unwinding too, puts back the state it found.
///
/// It reads the register once, and writes it only if it has to: a thread that's as it should be pays for the
/// read and a comparison.
///
/// Hold it round calls that aren't inlined and that write what they work out to memory, as a simulation's step
/// does to its world, and never round a few sums in one function. The compiler takes the state never to change, so
/// it may carry a sum it can see past either end of this, into the state outside. That a sum's numbers are loaded
/// in between is no help: nothing can write behind a shared reference, so it may load them sooner too.
///
/// Drop them in the reverse of the order they were taken, as locals do. One dropped before another taken after it
/// puts its spoiled state back under that one.
///
/// ```
/// use sapphire_math::float_state::{DefaultFloats, FloatState};
///
/// let floats = DefaultFloats::hold();
/// assert_eq!(FloatState::current(), FloatState::DEFAULT);
/// assert_eq!(floats.found(), None, "nothing had changed this thread's");
/// ```
#[must_use = "the state goes back when this drops"]
pub struct DefaultFloats {
    spoiled: Option<PutBack>,
    /// A register is its thread's own, so this stays on it.
    _on_this_thread: PhantomData<*const ()>,
}

impl DefaultFloats {
    pub fn hold() -> Self {
        let register = arch::read();
        let spoiled = (FloatState::of(register) != FloatState::DEFAULT).then(|| {
            // SAFETY: it's the state Rust assumes.
            unsafe { arch::write(arch::DEFAULT) };
            PutBack(register)
        });
        Self { spoiled, _on_this_thread: PhantomData }
    }

    /// The state it found this thread in, if that wasn't the default.
    #[must_use]
    pub fn found(&self) -> Option<FloatState> {
        self.spoiled.as_ref().map(|register| FloatState::of(register.0))
    }
}

/// Writes the register back as it was read, status flags and all, when it's dropped.
struct PutBack(u64);

impl Drop for PutBack {
    fn drop(&mut self) {
        // SAFETY: this thread was already in this state when it was read, so its code is no worse off after.
        unsafe { arch::write(self.0) };
    }
}

/// `MXCSR`. The intrinsics for it are deprecated in favour of assembly.
#[cfg(target_arch = "x86_64")]
mod arch {
    use std::arch::asm;

    use super::FloatState;

    pub const REGISTER: &str = "MXCSR";
    /// Every exception masked, and nothing else.
    pub const DEFAULT: u64 = 0x1F80;
    /// All but the six status flags at the bottom.
    pub const CONTROL: u64 = !0x3F;
    pub const SPOILED: &[(&str, FloatState)] = &[
        ("flush to zero", FloatState(DEFAULT | 1 << 15)),
        ("denormals are zero", FloatState(DEFAULT | 1 << 6)),
        ("round up", FloatState(DEFAULT | 0b10 << 13)),
    ];

    pub fn read() -> u64 {
        let mut register = 0_u32;
        // SAFETY: it stores four bytes, into a `u32` of our own.
        unsafe { asm!("stmxcsr [{}]", in(reg) &raw mut register, options(nostack, preserves_flags)) };
        u64::from(register)
    }

    /// Not `nomem`, so the compiler moves nothing past it that writes memory this might read. Sums it can see, and
    /// what they load from behind a shared reference, it may ([`DefaultFloats`](super::DefaultFloats)).
    ///
    /// # Safety
    ///
    /// `register` was read from this register, or sets no reserved bit; and the caller answers for the float
    /// code that runs in the state it sets.
    pub unsafe fn write(register: u64) {
        let register = register as u32;
        // SAFETY: it loads four bytes, from a `u32` of our own, and the caller answers for the rest.
        unsafe { asm!("ldmxcsr [{}]", in(reg) &raw const register, options(nostack, readonly)) };
    }
}

/// `FPCR`. Zero is the default, and is right on any processor: the bits only newer ones have (`AH`, `FIZ` and
/// `NEP`, of `FEAT_AFP`) are to be written as zero by whoever doesn't know them.
#[cfg(target_arch = "aarch64")]
mod arch {
    use std::arch::asm;

    use super::FloatState;

    pub const REGISTER: &str = "FPCR";
    pub const DEFAULT: u64 = 0;
    /// All of it: the status flags have a register of their own, `FPSR`.
    pub const CONTROL: u64 = !0;
    pub const SPOILED: &[(&str, FloatState)] =
        &[("flush to zero", FloatState(1 << 24)), ("round up", FloatState(0b01 << 22))];

    pub fn read() -> u64 {
        let register;
        // SAFETY: it only reads the register.
        unsafe { asm!("mrs {}, fpcr", out(reg) register, options(nomem, nostack, preserves_flags)) };
        register
    }

    /// Not `nomem`, so the compiler moves nothing past it that writes memory this might read. Sums it can see, and
    /// what they load from behind a shared reference, it may ([`DefaultFloats`](super::DefaultFloats)).
    ///
    /// # Safety
    ///
    /// The caller answers for the float code that runs in the state it sets.
    pub unsafe fn write(register: u64) {
        // SAFETY: the caller answers for it.
        unsafe { asm!("msr fpcr, {}", in(reg) register, options(nostack, preserves_flags)) };
    }
}

#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
compile_error!("say how this processor's floating-point state is read and set, or replays may differ on it");

#[cfg(test)]
mod tests {
    use std::hint::black_box;
    use std::panic::{AssertUnwindSafe, catch_unwind};

    use super::*;

    /// A subnormal result, a subnormal input and a rounding, which between them tell every spoiled state from
    /// the default. Never inlined, or the compiler carries the sums past the change of state they're to show.
    #[inline(never)]
    fn sums() -> [u32; 3] {
        let half = black_box(0.5_f32);
        [
            (black_box(f32::MIN_POSITIVE) * half).to_bits(),
            (black_box(f32::from_bits(1 << 22)) * black_box(4.0)).to_bits(),
            (black_box(1.0_f32) + black_box(f32::EPSILON) * black_box(0.25)).to_bits(),
        ]
    }

    const RIGHT: [u32; 3] = [1 << 22, 2 << 23, 0x3F80_0000];

    #[test]
    fn a_thread_starts_in_the_default_state() {
        assert_eq!(FloatState::current(), FloatState::DEFAULT);
        let started = std::thread::spawn(FloatState::current).join().expect("it only reads");
        assert_eq!(started, FloatState::DEFAULT);
        assert_eq!(sums(), RIGHT);
    }

    #[test]
    fn a_thread_as_it_should_be_is_left_alone() {
        let floats = DefaultFloats::hold();
        assert_eq!(floats.found(), None);
        assert_eq!(sums(), RIGHT);
        drop(floats);
        assert_eq!(FloatState::current(), FloatState::DEFAULT);
    }

    #[test]
    fn a_spoiled_thread_sums_right_while_held_and_gets_its_own_state_back() {
        for &(name, state) in FloatState::SPOILED {
            // SAFETY: the sums made while it's spoiled are there to be wrong.
            let (before, held, after) = unsafe {
                state.spoil_while(|| {
                    let before = sums();
                    let floats = DefaultFloats::hold();
                    let held = (floats.found(), FloatState::current(), sums());
                    drop(floats);
                    (before, held, (FloatState::current(), sums()))
                })
            };
            assert_ne!(before, RIGHT, "{name} spoils something");
            assert_eq!(held, (Some(state), FloatState::DEFAULT, RIGHT), "{name}");
            assert_eq!(after, (state, before), "{name}");
            assert_eq!(FloatState::current(), FloatState::DEFAULT, "{name}");
        }
    }

    #[test]
    fn a_panic_gives_the_state_back() {
        for &(name, state) in FloatState::SPOILED {
            // SAFETY: nothing here computes with floats but in the state held.
            let (panicked, after) = unsafe {
                state.spoil_while(|| {
                    let panicked = catch_unwind(AssertUnwindSafe(|| {
                        let _floats = DefaultFloats::hold();
                        panic!("in between");
                    }));
                    (panicked.is_err(), FloatState::current())
                })
            };
            assert!(panicked, "{name}");
            assert_eq!(after, state, "{name}");
        }
    }

    /// One inside another changes nothing: only the outermost found anything to put back.
    #[test]
    fn holding_twice_is_holding_once() {
        for &(name, state) in FloatState::SPOILED {
            // SAFETY: nothing here computes with floats.
            let found = unsafe {
                state.spoil_while(|| {
                    let outer = DefaultFloats::hold();
                    let inner = DefaultFloats::hold();
                    let found = inner.found();
                    drop(inner);
                    let between = FloatState::current();
                    drop(outer);
                    (found, between, FloatState::current())
                })
            };
            assert_eq!(found, (None, FloatState::DEFAULT, state), "{name}");
        }
    }

    /// Status flags aren't a state: a sum that rounds raises one, on every thread there is.
    #[test]
    fn a_flag_raised_by_a_sum_is_no_spoiled_state() {
        black_box(black_box(1.0_f32) / black_box(3.0));
        assert_eq!(FloatState::current(), FloatState::DEFAULT);
        assert_eq!(DefaultFloats::hold().found(), None);
    }
}
