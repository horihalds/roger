//! Anti-replay window for a single `(session, direction)` receive key.
//!
//! Protocol v1 uses a 1024-counter window. Call [`ReplayWindow::can_accept`]
//! before decryption and [`ReplayWindow::mark_accepted`] only after AEAD and
//! payload/rate-limit validation succeed.

use std::fmt;

/// Replay window width in counters.
pub const REPLAY_WINDOW_BITS: usize = 1024;
const WORDS: usize = REPLAY_WINDOW_BITS / 64;

/// Replay validation failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplayError {
    ZeroCounter,
    TooOld,
    Duplicate,
}

impl fmt::Display for ReplayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ZeroCounter => f.write_str("packet counter 0 is invalid"),
            Self::TooOld => f.write_str("packet counter is older than the replay window"),
            Self::Duplicate => f.write_str("packet counter was already accepted"),
        }
    }
}

impl std::error::Error for ReplayError {}

/// 1024-counter replay window. Bit 0 represents the highest accepted counter;
/// bit `N` represents `highest - N`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplayWindow {
    initialized: bool,
    highest: u64,
    bitmap: [u64; WORDS],
}

impl Default for ReplayWindow {
    fn default() -> Self {
        Self::new()
    }
}

impl ReplayWindow {
    pub const fn new() -> Self {
        Self {
            initialized: false,
            highest: 0,
            bitmap: [0; WORDS],
        }
    }

    pub const fn highest(&self) -> Option<u64> {
        if self.initialized {
            Some(self.highest)
        } else {
            None
        }
    }

    fn bit_is_set(&self, offset: usize) -> bool {
        let word = offset / 64;
        let bit = offset % 64;
        (self.bitmap[word] & (1_u64 << bit)) != 0
    }

    fn set_bit(&mut self, offset: usize) {
        let word = offset / 64;
        let bit = offset % 64;
        self.bitmap[word] |= 1_u64 << bit;
    }

    /// Check whether `counter` would be accepted without mutating the window.
    pub fn can_accept(&self, counter: u64) -> Result<(), ReplayError> {
        if counter == 0 {
            return Err(ReplayError::ZeroCounter);
        }
        if !self.initialized || counter > self.highest {
            return Ok(());
        }
        let distance = self.highest - counter;
        if distance >= REPLAY_WINDOW_BITS as u64 {
            return Err(ReplayError::TooOld);
        }
        if self.bit_is_set(distance as usize) {
            return Err(ReplayError::Duplicate);
        }
        Ok(())
    }

    /// Record an authenticated, validated packet. Rechecks the replay rules so
    /// callers cannot accidentally accept a rejected counter.
    pub fn mark_accepted(&mut self, counter: u64) -> Result<(), ReplayError> {
        self.can_accept(counter)?;
        if !self.initialized {
            self.initialized = true;
            self.highest = counter;
            self.bitmap = [0; WORDS];
            self.bitmap[0] = 1;
            return Ok(());
        }
        if counter > self.highest {
            let shift = counter - self.highest;
            if shift >= REPLAY_WINDOW_BITS as u64 {
                self.bitmap = [0; WORDS];
            } else {
                self.shift_bitmap(shift as usize);
            }
            self.highest = counter;
            self.bitmap[0] |= 1;
        } else {
            let offset = (self.highest - counter) as usize;
            self.set_bit(offset);
        }
        Ok(())
    }

    /// Shift all existing bits to higher offsets by `shift` (1..1024).
    fn shift_bitmap(&mut self, shift: usize) {
        let word_shift = shift / 64;
        let bit_shift = shift % 64;
        let old = self.bitmap;
        let mut new = [0_u64; WORDS];
        for (dst, word) in new.iter_mut().enumerate() {
            let src = dst as isize - word_shift as isize;
            let mut value = 0_u64;
            if src >= 0 {
                value |= old[src as usize] << bit_shift;
            }
            if bit_shift != 0 && src > 0 {
                value |= old[(src - 1) as usize] >> (64 - bit_shift);
            }
            *word = value;
        }
        self.bitmap = new;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_zero_and_duplicates() {
        let mut window = ReplayWindow::new();
        assert_eq!(window.can_accept(0), Err(ReplayError::ZeroCounter));
        assert_eq!(window.mark_accepted(0), Err(ReplayError::ZeroCounter));
        assert_eq!(window.highest(), None);
        assert_eq!(window.can_accept(1), Ok(()));
        assert_eq!(window.highest(), None); // check does not mutate
        assert_eq!(window.mark_accepted(1), Ok(()));
        assert_eq!(window.highest(), Some(1));
        assert_eq!(window.can_accept(1), Err(ReplayError::Duplicate));
        assert_eq!(window.mark_accepted(1), Err(ReplayError::Duplicate));
    }

    #[test]
    fn accepts_out_of_order_within_window_and_rejects_too_old() {
        let mut window = ReplayWindow::new();
        window.mark_accepted(1025).expect("mark");
        // Window covers 1025 down to 2 inclusive.
        assert_eq!(window.can_accept(2), Ok(()));
        assert_eq!(window.can_accept(1024), Ok(()));
        assert_eq!(window.can_accept(1), Err(ReplayError::TooOld));
        window.mark_accepted(2).expect("mark old edge");
        window.mark_accepted(1024).expect("mark recent");
        assert_eq!(window.can_accept(2), Err(ReplayError::Duplicate));
        assert_eq!(window.can_accept(1024), Err(ReplayError::Duplicate));
    }

    #[test]
    fn advances_across_many_word_boundaries() {
        let mut window = ReplayWindow::new();
        window.mark_accepted(10).expect("mark");
        window.mark_accepted(200).expect("mark");
        assert_eq!(window.can_accept(10), Err(ReplayError::Duplicate));
        assert_eq!(window.can_accept(199), Ok(()));
        // Jump beyond the window clears old bits.
        window.mark_accepted(2000).expect("mark");
        assert_eq!(window.can_accept(10), Err(ReplayError::TooOld));
        assert_eq!(window.can_accept(199), Err(ReplayError::TooOld));
        assert_eq!(window.can_accept(999), Ok(()));
        assert_eq!(window.can_accept(976), Err(ReplayError::TooOld));
        assert_eq!(window.can_accept(977), Ok(())); // 2000 - 1023
    }

    #[test]
    fn matches_reference_model_on_random_sequence() {
        let mut window = ReplayWindow::new();
        let mut seen = std::collections::BTreeSet::new();
        let mut highest: Option<u64> = None;
        let mut state = 0x1234_5678_9abc_def0_u64;
        for _ in 0..5000 {
            state ^= state >> 12;
            state ^= state << 25;
            state ^= state >> 27;
            let counter = (state % 3000) + 1;
            let model = match highest {
                None => Ok(()),
                Some(h) if counter > h => Ok(()),
                Some(h) if h - counter >= REPLAY_WINDOW_BITS as u64 => Err(ReplayError::TooOld),
                Some(_) if seen.contains(&counter) => Err(ReplayError::Duplicate),
                Some(_) => Ok(()),
            };
            assert_eq!(window.can_accept(counter), model, "counter={counter}");
            if model.is_ok() {
                window.mark_accepted(counter).expect("mark");
                seen.insert(counter);
                if counter > highest.unwrap_or(0) {
                    highest = Some(counter);
                }
            }
        }
    }
}
