//! Workload-specific resource budgets with adaptive concurrency.
//!
//! Each workload class (chat, research, browser/image) gets an
//! [`AdaptiveLimiter`] bounded by a minimum and maximum concurrency. The
//! limiter shrinks toward the minimum after failures and grows back toward
//! the maximum after sustained success, so a degrading backend sheds load
//! instead of queueing unbounded work behind it.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use tokio::sync::Notify;

/// Consecutive successes required before the limiter grows by one.
const GROWTH_THRESHOLD: usize = 8;

/// Adaptive concurrency limiter for one workload class.
#[derive(Clone)]
pub struct AdaptiveLimiter {
    inner: Arc<LimiterInner>,
}

struct LimiterInner {
    limit: AtomicUsize,
    min: usize,
    max: usize,
    in_flight: AtomicUsize,
    consecutive_successes: AtomicUsize,
    notify: Notify,
}

impl AdaptiveLimiter {
    /// Create a limiter bounded by `min` and `max` concurrent operations.
    pub fn new(min: usize, max: usize) -> Self {
        let max = max.max(min).max(1);
        Self {
            inner: Arc::new(LimiterInner {
                limit: AtomicUsize::new(max),
                min: min.min(max),
                max,
                in_flight: AtomicUsize::new(0),
                consecutive_successes: AtomicUsize::new(0),
                notify: Notify::new(),
            }),
        }
    }

    /// Current effective concurrency limit.
    pub fn limit(&self) -> usize {
        self.inner.limit.load(Ordering::Acquire)
    }

    /// Number of operations currently in flight.
    pub fn in_flight(&self) -> usize {
        self.inner.in_flight.load(Ordering::Acquire)
    }

    /// Acquire a permit, waiting while the workload is at its limit.
    pub async fn acquire(&self) -> AdaptivePermit {
        loop {
            let current = self.inner.in_flight.load(Ordering::Acquire);
            if current < self.inner.limit.load(Ordering::Acquire) {
                if self
                    .inner
                    .in_flight
                    .compare_exchange_weak(
                        current,
                        current + 1,
                        Ordering::AcqRel,
                        Ordering::Acquire,
                    )
                    .is_ok()
                {
                    break;
                }
                continue;
            }
            self.inner.notify.notified().await;
        }
        AdaptivePermit {
            inner: self.inner.clone(),
        }
    }

    /// Record a successful operation. Sustained success grows the limit.
    pub fn record_success(&self) {
        let successes = self
            .inner
            .consecutive_successes
            .fetch_add(1, Ordering::AcqRel)
            + 1;
        if successes >= GROWTH_THRESHOLD {
            self.inner.consecutive_successes.store(0, Ordering::Release);
            let limit = self.inner.limit.load(Ordering::Acquire);
            if limit < self.inner.max {
                self.inner.limit.store(limit + 1, Ordering::Release);
                self.inner.notify.notify_one();
            }
        }
    }

    /// Record a failed or timed-out operation. Failures shrink the limit
    /// toward the minimum and reset the growth streak.
    pub fn record_failure(&self) {
        self.inner.consecutive_successes.store(0, Ordering::Release);
        let limit = self.inner.limit.load(Ordering::Acquire);
        if limit > self.inner.min {
            self.inner.limit.store(limit - 1, Ordering::Release);
        }
    }
}

/// RAII permit for an [`AdaptiveLimiter`].
pub struct AdaptivePermit {
    inner: Arc<LimiterInner>,
}

impl Drop for AdaptivePermit {
    fn drop(&mut self) {
        self.inner.in_flight.fetch_sub(1, Ordering::AcqRel);
        self.inner.notify.notify_one();
    }
}

impl AdaptivePermit {
    /// Record the operation as successful (grows the limit after a streak).
    pub fn succeed(&self) {
        self.inner
            .consecutive_successes
            .fetch_add(1, Ordering::AcqRel);
        let successes = self.inner.consecutive_successes.load(Ordering::Acquire);
        if successes >= GROWTH_THRESHOLD {
            self.inner.consecutive_successes.store(0, Ordering::Release);
            let limit = self.inner.limit.load(Ordering::Acquire);
            if limit < self.inner.max {
                self.inner.limit.store(limit + 1, Ordering::Release);
                self.inner.notify.notify_one();
            }
        }
    }

    /// Record the operation as failed or timed out (shrinks the limit).
    pub fn fail(&self) {
        self.inner.consecutive_successes.store(0, Ordering::Release);
        let limit = self.inner.limit.load(Ordering::Acquire);
        if limit > self.inner.min {
            self.inner.limit.store(limit - 1, Ordering::Release);
        }
    }
}

/// Per-workload budget configuration.
#[derive(Clone, Debug)]
pub struct WorkloadBudgets {
    /// Chat completion concurrency bounds.
    pub chat: (usize, usize),
    /// Research/scrape/crawl/extract concurrency bounds.
    pub research: (usize, usize),
    /// Browser session and image generation concurrency bounds.
    pub browser: (usize, usize),
}

impl Default for WorkloadBudgets {
    fn default() -> Self {
        Self {
            chat: (2, 8),
            research: (2, 8),
            browser: (1, 4),
        }
    }
}

impl WorkloadBudgets {
    /// Build the limiter set from these budgets.
    pub fn limiters(&self) -> WorkloadLimiters {
        WorkloadLimiters {
            chat: AdaptiveLimiter::new(self.chat.0, self.chat.1),
            research: AdaptiveLimiter::new(self.research.0, self.research.1),
            browser: AdaptiveLimiter::new(self.browser.0, self.browser.1),
        }
    }
}

/// The limiter set used by the scheduler.
#[derive(Clone)]
pub struct WorkloadLimiters {
    pub chat: AdaptiveLimiter,
    pub research: AdaptiveLimiter,
    pub browser: AdaptiveLimiter,
}

/// Wait up to `timeout` for a permit; used by tests and bounded callers.
pub async fn acquire_with_timeout(
    limiter: &AdaptiveLimiter,
    timeout: Duration,
) -> Option<AdaptivePermit> {
    tokio::time::timeout(timeout, limiter.acquire()).await.ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn starts_at_max_and_shrinks_on_failure() {
        let limiter = AdaptiveLimiter::new(2, 4);
        assert_eq!(limiter.limit(), 4);
        limiter.record_failure();
        assert_eq!(limiter.limit(), 3);
        limiter.record_failure();
        limiter.record_failure();
        limiter.record_failure();
        assert_eq!(limiter.limit(), 2);
        // Never below the minimum.
        limiter.record_failure();
        assert_eq!(limiter.limit(), 2);
    }

    #[tokio::test]
    async fn grows_after_sustained_success() {
        let limiter = AdaptiveLimiter::new(1, 3);
        // Shrink first so there is room to grow.
        limiter.record_failure();
        assert_eq!(limiter.limit(), 2);
        for _ in 0..GROWTH_THRESHOLD {
            limiter.record_success();
        }
        assert_eq!(limiter.limit(), 3);
        // Capped at the maximum.
        for _ in 0..GROWTH_THRESHOLD {
            limiter.record_success();
        }
        assert_eq!(limiter.limit(), 3);
    }

    #[tokio::test]
    async fn failure_resets_growth_streak() {
        let limiter = AdaptiveLimiter::new(1, 4);
        limiter.record_failure();
        for _ in 0..GROWTH_THRESHOLD - 1 {
            limiter.record_success();
        }
        limiter.record_failure();
        for _ in 0..GROWTH_THRESHOLD - 1 {
            limiter.record_success();
        }
        // Streak restarted: 7 successes after the failure, below the
        // threshold, so the limit stays at the post-failure value.
        assert_eq!(limiter.limit(), 2);
    }

    #[tokio::test]
    async fn permits_block_at_limit_and_release() {
        let limiter = AdaptiveLimiter::new(1, 1);
        let _p1 = limiter.acquire().await;
        assert_eq!(limiter.in_flight(), 1);
        let acquired = acquire_with_timeout(&limiter, Duration::from_millis(50)).await;
        assert!(acquired.is_none(), "second permit must block at limit");
        drop(_p1);
        let _p2 = acquire_with_timeout(&limiter, Duration::from_millis(500))
            .await
            .expect("permit after release");
        assert_eq!(limiter.in_flight(), 1);
    }

    #[test]
    fn budgets_default_sane() {
        let budgets = WorkloadBudgets::default();
        let limiters = budgets.limiters();
        assert_eq!(limiters.chat.limit(), budgets.chat.1);
        assert_eq!(limiters.research.limit(), budgets.research.1);
        assert_eq!(limiters.browser.limit(), budgets.browser.1);
    }
}
