//! Authenticated-sender packet token bucket (v1: 60 packets/s burst 60).

use std::fmt;
use std::time::Duration;

/// Token bucket configuration for one voice session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TokenBucketConfig {
    pub packets_per_second: u32,
    pub burst_packets: u32,
}

impl Default for TokenBucketConfig {
    fn default() -> Self {
        Self {
            packets_per_second: 60,
            burst_packets: 60,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenBucketError {
    InvalidRate,
    InvalidBurst,
}

impl fmt::Display for TokenBucketError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidRate => f.write_str("token bucket rate must be greater than zero"),
            Self::InvalidBurst => f.write_str("token bucket burst must be greater than zero"),
        }
    }
}

impl std::error::Error for TokenBucketError {}

/// Monotonic-clock token bucket. Call [`TokenBucket::allow`] with a monotonic
/// timestamp for each authenticated packet before forwarding/replying.
#[derive(Debug, Clone, PartialEq)]
pub struct TokenBucket {
    capacity: f64,
    refill_per_second: f64,
    tokens: f64,
    last: Option<Duration>,
}

impl TokenBucket {
    pub fn new(config: TokenBucketConfig) -> Result<Self, TokenBucketError> {
        if config.packets_per_second == 0 {
            return Err(TokenBucketError::InvalidRate);
        }
        if config.burst_packets == 0 {
            return Err(TokenBucketError::InvalidBurst);
        }
        let capacity = f64::from(config.burst_packets);
        Ok(Self {
            capacity,
            refill_per_second: f64::from(config.packets_per_second),
            tokens: capacity,
            last: None,
        })
    }

    /// Default v1 bucket: 60 packets/s sustained, burst 60.
    pub fn default_v1() -> Self {
        Self::new(TokenBucketConfig::default()).expect("default token bucket is valid")
    }

    pub fn available_tokens(&self) -> f64 {
        self.tokens
    }

    /// Consume one token at `now`; returns `false` if the packet must be
    /// dropped silently. A backwards timestamp does not refill tokens.
    pub fn allow(&mut self, now: Duration) -> bool {
        match self.last {
            None => {
                self.tokens = self.capacity;
                self.last = Some(now);
            }
            Some(last) if now > last => {
                let elapsed = now.saturating_sub(last).as_secs_f64();
                self.tokens = (self.tokens + elapsed * self.refill_per_second).min(self.capacity);
                self.last = Some(now);
            }
            Some(_) => {}
        }
        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn burst_then_refill_and_reject_excess() {
        let mut bucket = TokenBucket::default_v1();
        let start = Duration::from_secs(10);
        for _ in 0..60 {
            assert!(bucket.allow(start));
        }
        assert!(!bucket.allow(start));
        assert!(!bucket.allow(start + Duration::from_millis(10)));
        // 50 ms refills 3 tokens at 60/s.
        assert!(bucket.allow(start + Duration::from_millis(60)));
        assert!(bucket.allow(start + Duration::from_millis(60)));
        assert!(bucket.allow(start + Duration::from_millis(60)));
        assert!(!bucket.allow(start + Duration::from_millis(60)));
    }

    #[test]
    fn refill_is_capped_at_burst_capacity() {
        let mut bucket = TokenBucket::default_v1();
        let start = Duration::from_secs(1);
        assert!(bucket.allow(start));
        assert!(bucket.allow(start + Duration::from_secs(3600)));
        assert!(bucket.allow(start + Duration::from_secs(3600)));
        assert!((bucket.available_tokens() - 58.0).abs() < 1e-9);
    }

    #[test]
    fn backwards_time_does_not_refill() {
        let mut bucket = TokenBucket::default_v1();
        let start = Duration::from_secs(10);
        for _ in 0..60 {
            assert!(bucket.allow(start));
        }
        assert!(!bucket.allow(start - Duration::from_secs(1)));
        assert!(!bucket.allow(start));
        assert!(bucket.allow(start + Duration::from_secs(1)));
    }

    #[test]
    fn invalid_config_is_rejected() {
        assert_eq!(
            TokenBucket::new(TokenBucketConfig {
                packets_per_second: 0,
                burst_packets: 60
            }),
            Err(TokenBucketError::InvalidRate)
        );
        assert_eq!(
            TokenBucket::new(TokenBucketConfig {
                packets_per_second: 60,
                burst_packets: 0
            }),
            Err(TokenBucketError::InvalidBurst)
        );
    }
}
