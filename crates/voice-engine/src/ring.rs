//! Bounded lock-free single-producer/single-consumer ring buffer for f32 audio.
//!
//! The audio callback only calls `push`/`pop` (atomic loads/stores, no
//! allocation, locking, blocking, logging or I/O). Capacity is fixed at
//! construction and rounded up to a power of two. Samples are stored as atomic
//! bit patterns so the implementation needs no `unsafe` code.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

struct RingShared {
    buffer: Box<[AtomicU32]>,
    capacity: usize,
    mask: usize,
    head: AtomicUsize,
    tail: AtomicUsize,
}

/// Producer endpoint for an [`AudioRing`].
pub struct AudioProducer {
    ring: Arc<RingShared>,
}

/// Consumer endpoint for an [`AudioRing`].
pub struct AudioConsumer {
    ring: Arc<RingShared>,
}

/// Create a bounded SPSC audio ring with at least `capacity` f32 slots.
pub fn audio_ring(capacity: usize) -> (AudioProducer, AudioConsumer) {
    let capacity = capacity.max(2).next_power_of_two();
    let buffer: Vec<AtomicU32> = (0..capacity).map(|_| AtomicU32::new(0)).collect();
    let ring = Arc::new(RingShared {
        buffer: buffer.into_boxed_slice(),
        capacity,
        mask: capacity - 1,
        head: AtomicUsize::new(0),
        tail: AtomicUsize::new(0),
    });
    (
        AudioProducer {
            ring: Arc::clone(&ring),
        },
        AudioConsumer { ring },
    )
}

impl AudioProducer {
    pub fn capacity(&self) -> usize {
        self.ring.capacity
    }

    /// Number of queued samples (approximate snapshot).
    pub fn len(&self) -> usize {
        let head = self.ring.head.load(Ordering::Relaxed);
        let tail = self.ring.tail.load(Ordering::Acquire);
        head.wrapping_sub(tail)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Push one sample. Returns false if the ring is full (sample dropped).
    #[inline]
    pub fn push(&self, sample: f32) -> bool {
        let head = self.ring.head.load(Ordering::Relaxed);
        let tail = self.ring.tail.load(Ordering::Acquire);
        if head.wrapping_sub(tail) >= self.ring.capacity {
            return false;
        }
        let index = head & self.ring.mask;
        self.ring.buffer[index].store(sample.to_bits(), Ordering::Relaxed);
        self.ring
            .head
            .store(head.wrapping_add(1), Ordering::Release);
        true
    }

    /// Push a slice, returning how many samples were accepted.
    #[inline]
    pub fn push_slice(&self, samples: &[f32]) -> usize {
        let mut accepted = 0;
        for &sample in samples {
            if !self.push(sample) {
                break;
            }
            accepted += 1;
        }
        accepted
    }
}

impl AudioConsumer {
    pub fn capacity(&self) -> usize {
        self.ring.capacity
    }

    /// Number of queued samples (approximate snapshot).
    pub fn len(&self) -> usize {
        let head = self.ring.head.load(Ordering::Acquire);
        let tail = self.ring.tail.load(Ordering::Relaxed);
        head.wrapping_sub(tail)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Pop one sample, or None if empty.
    #[inline]
    pub fn pop(&self) -> Option<f32> {
        let tail = self.ring.tail.load(Ordering::Relaxed);
        let head = self.ring.head.load(Ordering::Acquire);
        if tail == head {
            return None;
        }
        let index = tail & self.ring.mask;
        let bits = self.ring.buffer[index].load(Ordering::Relaxed);
        self.ring
            .tail
            .store(tail.wrapping_add(1), Ordering::Release);
        Some(f32::from_bits(bits))
    }

    /// Pop up to `out.len()` samples, returning how many were read.
    #[inline]
    pub fn pop_slice(&self, out: &mut [f32]) -> usize {
        let mut read = 0;
        for slot in out {
            let Some(sample) = self.pop() else {
                break;
            };
            *slot = sample;
            read += 1;
        }
        read
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_pop_and_wraparound() {
        let (producer, consumer) = audio_ring(4);
        assert_eq!(producer.capacity(), 4);
        assert!(consumer.pop().is_none());
        assert!(producer.push(1.0));
        assert!(producer.push(2.0));
        assert!(producer.push(3.0));
        assert!(producer.push(4.0));
        assert!(!producer.push(5.0));
        assert_eq!(consumer.pop(), Some(1.0));
        assert_eq!(consumer.pop(), Some(2.0));
        assert!(producer.push(5.0));
        assert!(producer.push(6.0));
        assert_eq!(consumer.pop_slice(&mut [0.0; 4]), 4);
        let mut out = [0.0; 4];
        let n = consumer.pop_slice(&mut out);
        assert_eq!(n, 0);
        assert!(producer.push_slice(&[7.0, 8.0]) == 2);
        assert_eq!(consumer.pop_slice(&mut out[..2]), 2);
        assert_eq!(out[..2], [7.0, 8.0]);
    }

    #[test]
    fn concurrent_spsc_preserves_order() {
        let (producer, consumer) = audio_ring(64);
        let sender = std::thread::spawn(move || {
            for i in 0..10_000u32 {
                while !producer.push(i as f32) {
                    std::thread::yield_now();
                }
            }
        });
        let mut received = Vec::with_capacity(10_000);
        while received.len() < 10_000 {
            let mut batch = [0.0; 32];
            let n = consumer.pop_slice(&mut batch);
            received.extend_from_slice(&batch[..n]);
            if n == 0 {
                std::thread::yield_now();
            }
        }
        sender.join().expect("producer thread panicked");
        for (i, value) in received.into_iter().enumerate() {
            assert_eq!(value, i as f32);
        }
    }
}
