//! Offline arbitrary-precision calculator & unit converter powered by `fend-core`.
//!
//! 100% offline (no exchange-rate network handler) and guarded by a 40 ms timeout
//! interrupt so pathological expressions (e.g. `9^9^9`) can never hang the UI.

#![forbid(unsafe_code)]

use std::time::{Duration, Instant};

struct TimeoutInterrupt {
    deadline: Instant,
}

impl fend_core::Interrupt for TimeoutInterrupt {
    fn should_interrupt(&self) -> bool {
        Instant::now() >= self.deadline
    }
}

/// Evaluates an explicit calculator expression (after `=`).
pub fn evaluate_explicit(expr: &str) -> Result<String, String> {
    let trimmed = expr.trim();
    if trimmed.is_empty() {
        return Err("Type an expression, e.g. 2^10 or 5 km to miles".to_string());
    }

    let mut ctx = fend_core::Context::new();
    let interrupt = TimeoutInterrupt {
        deadline: Instant::now() + Duration::from_millis(40),
    };

    fend_core::evaluate_with_interrupt(trimmed, &mut ctx, &interrupt)
        .map(|res| res.get_main_result().trim().to_string())
        .map_err(|e| e.to_string())
}

/// Auto-detects math/unit expressions typed WITHOUT `=`.
/// Only runs when the query contains a digit and a math operator or ` to ` unit conversion.
pub fn evaluate_auto(query: &str) -> Option<String> {
    let q = query.trim();
    if q.len() < 3 || !q.chars().any(|c| c.is_ascii_digit()) {
        return None;
    }
    let has_math_cue = q.contains('+')
        || q.contains('-')
        || q.contains('*')
        || q.contains('/')
        || q.contains('^')
        || q.contains('%')
        || q.contains('(')
        || q.to_ascii_lowercase().contains(" to ")
        || q.to_ascii_lowercase().contains(" in ");

    if !has_math_cue {
        return None;
    }

    let out = evaluate_explicit(q).ok()?;
    if out.is_empty() || out.eq_ignore_ascii_case(q) {
        None
    } else {
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluates_powers_and_unit_conversions() {
        assert_eq!(evaluate_explicit("2^10").unwrap(), "1024");
        let miles = evaluate_explicit("5 km to miles").unwrap();
        assert!(miles.contains("3.106"), "unexpected conversion: {miles}");
    }

    #[test]
    fn auto_detect_skips_plain_words_and_catches_math() {
        assert_eq!(evaluate_auto("chrome"), None);
        assert_eq!(evaluate_auto("42"), None);
        assert_eq!(evaluate_auto("10 / 2").as_deref(), Some("5"));
        assert_eq!(evaluate_auto("2^10").as_deref(), Some("1024"));
    }
}
