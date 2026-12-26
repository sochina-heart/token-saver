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

        for compacted in [false, true] {
            let mut g = CacheGuard::default();
            g.observe("s", usage(500, 400), true, 100);
            g.observe("s", usage(500, 0), compacted, 101);
            g.observe("s", usage(500, 0), compacted, 102);
            assert!(!g.is_bypassed("s", 103));
        }
    }
}
