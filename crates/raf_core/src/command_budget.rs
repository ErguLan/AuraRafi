//! Wall-clock budget policy shared by the transport and the runtime runner.
//!
//! A request may declare how long it is allowed to run through
//! `ExecutionBudget::max_milliseconds`. The attached transport, the editor
//! queue and the headless player runner resolve the same number, so a long
//! capture is never cut by a fixed timeout while a request without a budget
//! keeps the historical default.

use std::time::Duration;

use serde_json::Value;

use crate::transaction::ExecutionBudget;

/// Budget applied when a request declares none.
pub const DEFAULT_COMMAND_BUDGET_MS: u64 = 120_000;
/// Smallest budget a request may ask for.
pub const MIN_COMMAND_BUDGET_MS: u64 = 5_000;
/// Largest budget a request may ask for.
pub const MAX_COMMAND_BUDGET_MS: u64 = 3_600_000;
/// Extra time the transport waits after the semantic budget expires.
pub const TRANSPORT_GRACE_MS: u64 = 15_000;

/// Clamps a requested budget into the supported range.
pub fn clamp_budget_ms(requested: u64) -> u64 {
    requested.clamp(MIN_COMMAND_BUDGET_MS, MAX_COMMAND_BUDGET_MS)
}

/// Resolves the semantic budget of one request.
pub fn resolve_budget_ms(budget: Option<&ExecutionBudget>) -> u64 {
    clamp_budget_ms(
        budget
            .and_then(|budget| budget.max_milliseconds)
            .unwrap_or(DEFAULT_COMMAND_BUDGET_MS),
    )
}

/// Resolves the budget of a command that may also carry `timeout_ms`.
///
/// The explicit parameter exists because runtime capture callers describe the
/// work they expect in the payload; the declared request budget stays the
/// fallback for every other command.
pub fn resolve_params_budget_ms(params: &Value, budget: Option<&ExecutionBudget>) -> u64 {
    if let Some(requested) = params.get("timeout_ms").and_then(Value::as_u64) {
        return clamp_budget_ms(requested);
    }
    resolve_budget_ms(budget)
}

/// Deadline the transport waits for one command.
///
/// The grace keeps a command that finishes exactly on its semantic budget from
/// being reported as a transport failure while the answer is still in flight.
pub fn transport_deadline(budget_ms: u64) -> Duration {
    Duration::from_millis(budget_ms.saturating_add(TRANSPORT_GRACE_MS))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_without_budget_keeps_the_historical_default() {
        assert_eq!(resolve_budget_ms(None), DEFAULT_COMMAND_BUDGET_MS);
    }

    #[test]
    fn a_declared_budget_is_honored_within_the_supported_range() {
        let budget = ExecutionBudget {
            max_milliseconds: Some(600_000),
            ..ExecutionBudget::default()
        };
        assert_eq!(resolve_budget_ms(Some(&budget)), 600_000);
        assert_eq!(resolve_budget_ms(Some(&budget)), 600_000);
        assert_eq!(
            transport_deadline(resolve_budget_ms(Some(&budget))),
            Duration::from_millis(600_000 + TRANSPORT_GRACE_MS)
        );
    }

    #[test]
    fn an_unreasonable_budget_is_clamped() {
        let tiny = ExecutionBudget {
            max_milliseconds: Some(10),
            ..ExecutionBudget::default()
        };
        let huge = ExecutionBudget {
            max_milliseconds: Some(u64::MAX),
            ..ExecutionBudget::default()
        };
        assert_eq!(resolve_budget_ms(Some(&tiny)), MIN_COMMAND_BUDGET_MS);
        assert_eq!(resolve_budget_ms(Some(&huge)), MAX_COMMAND_BUDGET_MS);
    }

    #[test]
    fn a_payload_timeout_wins_over_the_declared_budget() {
        let budget = ExecutionBudget {
            max_milliseconds: Some(600_000),
            ..ExecutionBudget::default()
        };
        let params = serde_json::json!({ "timeout_ms": 900_000 });
        assert_eq!(
            resolve_params_budget_ms(&params, Some(&budget)),
            900_000
        );
        let empty = serde_json::json!({});
        assert_eq!(
            resolve_params_budget_ms(&empty, Some(&budget)),
            600_000
        );
    }
}
