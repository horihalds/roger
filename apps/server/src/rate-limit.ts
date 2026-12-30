export type RateLimitDecision = {
  allowed: boolean;
  retryAfterSeconds: number;
};

type Bucket = {
  tokens: number;
  lastRefill: number;
};

export class TokenBucketLimiter {
  readonly capacity: number;
  readonly windowMs: number;
  readonly maxKeys: number;
  private readonly buckets = new Map<string, Bucket>();

  constructor(capacity: number, windowMs: number, maxKeys = 10_000) {
    if (!Number.isSafeInteger(capacity) || capacity < 1) {
      throw new Error("rate limit capacity must be >= 1");
    }
    if (!Number.isSafeInteger(windowMs) || windowMs < 1) {
      throw new Error("rate limit window must be >= 1ms");
    }
    this.capacity = capacity;
    this.windowMs = windowMs;
    this.maxKeys = maxKeys;
  }

  private evictIfNeeded(): void {
    while (this.buckets.size > this.maxKeys) {
      const oldest = this.buckets.keys().next();
      if (oldest.done) break;
      this.buckets.delete(oldest.value);
    }
  }

  check(key: string, now = Date.now()): RateLimitDecision {
    let bucket = this.buckets.get(key);
    if (bucket === undefined) {
      bucket = { tokens: this.capacity, lastRefill: now };
      this.buckets.set(key, bucket);
      this.evictIfNeeded();
    } else {
      const elapsed = Math.max(0, now - bucket.lastRefill);
      const refill = (elapsed / this.windowMs) * this.capacity;
      bucket.tokens = Math.min(this.capacity, bucket.tokens + refill);
      bucket.lastRefill = now;
      // Refresh insertion order for simple LRU-ish eviction.
      this.buckets.delete(key);
      this.buckets.set(key, bucket);
    }
    if (bucket.tokens >= 1) {
      bucket.tokens -= 1;
      return { allowed: true, retryAfterSeconds: 0 };
    }
    const msPerToken = this.windowMs / this.capacity;
    const retryAfterMs = Math.max(1, Math.ceil((1 - bucket.tokens) * msPerToken));
    return {
      allowed: false,
      retryAfterSeconds: Math.max(1, Math.ceil(retryAfterMs / 1000)),
    };
  }
}
