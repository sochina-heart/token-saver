use std::collections::HashMap;

use super::cache_usage::CacheUsage;

const MISS_TRIP_STREAK: u32 = 2;
const BYPASS_SECS: i64 = 600;
const MIN_PROMPT_TOKENS: u64 = 1000;

#[derive(Debug, Default)]
struct GuardState {
    seen_cache_hit: bool,
    zero_hit_streak_after_hit: u32,
    bypass_until: i64,
}

/// Per-session prompt-cache breaker. If a session previously had cache hits
/// and compaction is followed by repeated large prompts with zero cached
/// tokens, temporarily stop compacting that session so requests keep a stable
/// cached prefix while the issue is investigated.
#[derive(Debug, Default)]
pub struct CacheGuard {
    states: HashMap<String, GuardState>,
}

impl CacheGuard {
    pub fn is_bypassed(&self, key: &str, now: i64) -> bool {
        self.states
            .get(key)
            .map(|s| s.bypass_until > now)
            .unwrap_or(false)
    }

    pub fn observe(&mut self, key: &str, usage: CacheUsage, compacted: bool, now: i64) {
        if key.is_empty() || usage.prompt_tokens == 0 {
            return;
        }
        let state = self.states.entry(key.to_string()).or_default();
        if usage.cached_tokens > 0 {
            state.seen_cache_hit = true;
            state.zero_hit_streak_after_hit = 0;
            return;
        }
        if !state.seen_cache_hit || !compacted || usage.prompt_tokens < MIN_PROMPT_TOKENS {
            return;
        }
        state.zero_hit_streak_after_hit += 1;
        if state.zero_hit_streak_after_hit >= MISS_TRIP_STREAK {
            state.bypass_until = now.saturating_add(BYPASS_SECS);
            state.zero_hit_streak_after_hit = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usage(prompt: u64, cached: u64) -> CacheUsage {
        CacheUsage {
            prompt_tokens: prompt,
            cached_tokens: cached,
        }
    }

    #[test]
    fn no_trip_without_prior_cache_hit() {
        let mut g = CacheGuard::default();
        g.observe("s", usage(5000, 0), true, 100);
        g.observe("s", usage(5000, 0), true, 101);
        assert!(!g.is_bypassed("s", 102));
    }

    #[test]
    fn trips_after_repeated_zero_hits_with_compaction() {
        let mut g = CacheGuard::default();
        g.observe("s", usage(5000, 4000), true, 100);
        g.observe("s", usage(5000, 0), true, 101);
        assert!(!g.is_bypassed("s", 101));
        g.observe("s", usage(5000, 0), true, 102);
        assert!(g.is_bypassed("s", 102));
        assert!(g.is_bypassed("s", 102 + BYPASS_SECS - 1));
        assert!(!g.is_bypassed("s", 102 + BYPASS_SECS));
        assert!(!g.is_bypassed("other", 102));
    }

    #[test]
    fn cache_hit_or_small_or_uncompacted_requests_reset_or_skip() {
        let mut g = CacheGuard::default();
        g.observe("s", usage(5000, 4000), true, 100);
        g.observe("s", usage(5000, 0), true, 101);
        g.observe("s", usage(5000, 100), true, 102);
        g.observe("s", usage(5000, 0), true, 103);
        assert!(!g.is_bypassed("s", 104));

        let mut g = CacheGuard::default();
        g.observe("s", usage(500, 400), true, 100);
        g.observe("s", usage(500, 0), true, 101);
        g.observe("s", usage(500, 0), true, 102);
        assert!(!g.is_bypassed("s", 103));

        let mut g = CacheGuard::default();
        g.observe("s", usage(5000, 4000), true, 100);
        g.observe("s", usage(5000, 0), false, 101);
        g.observe("s", usage(5000, 0), false, 102);
        assert!(!g.is_bypassed("s", 103));
    }

    #[test]
    fn prompt_threshold_boundary_is_inclusive() {
        let mut below = CacheGuard::default();
        below.observe("s", usage(999, 500), true, 100);
        below.observe("s", usage(999, 0), true, 101);
        below.observe("s", usage(999, 0), true, 102);
        assert!(!below.is_bypassed("s", 103));

        let mut at = CacheGuard::default();
        at.observe("s", usage(1000, 500), true, 100);
        at.observe("s", usage(1000, 0), true, 101);
        at.observe("s", usage(1000, 0), true, 102);
        assert!(at.is_bypassed("s", 103));
    }

    #[test]
    fn sessions_are_isolated_and_unknown_key_is_not_bypassed() {
        let mut g = CacheGuard::default();
        g.observe("a", usage(5000, 4000), true, 100);
        g.observe("b", usage(5000, 4000), true, 100);
        g.observe("a", usage(5000, 0), true, 101);
        g.observe("a", usage(5000, 0), true, 102);
        assert!(g.is_bypassed("a", 103));
        assert!(!g.is_bypassed("b", 103));
        assert!(!g.is_bypassed("unknown", 103));

        g.observe("b", usage(5000, 0), true, 101);
        assert!(!g.is_bypassed("b", 103));
        g.observe("b", usage(5000, 0), true, 102);
        assert!(g.is_bypassed("b", 103));
    }

    #[test]
    fn zero_prompt_and_empty_key_are_ignored() {
        let mut g = CacheGuard::default();
        g.observe("", usage(5000, 4000), true, 100);
        g.observe("", usage(5000, 0), true, 101);
        g.observe("", usage(5000, 0), true, 102);
        assert!(!g.is_bypassed("", 103));

        g.observe("s", usage(0, 0), true, 100);
        g.observe("s", usage(0, 0), true, 101);
        assert!(!g.is_bypassed("s", 102));
    }

    #[test]
    fn retrips_after_bypass_expires() {
        let mut g = CacheGuard::default();
        g.observe("s", usage(5000, 4000), true, 100);
        g.observe("s", usage(5000, 0), true, 101);
        g.observe("s", usage(5000, 0), true, 102);
        assert!(g.is_bypassed("s", 102));
        let expired = 102 + BYPASS_SECS;
        assert!(!g.is_bypassed("s", expired));
        g.observe("s", usage(5000, 0), true, expired + 1);
        assert!(!g.is_bypassed("s", expired + 2));
        g.observe("s", usage(5000, 0), true, expired + 2);
        assert!(g.is_bypassed("s", expired + 3));
        assert!(g.is_bypassed("s", expired + 2 + BYPASS_SECS - 1));
    }
}
