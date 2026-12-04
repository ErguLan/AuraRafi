use serde::Deserialize;
use serde_json::{json, Value};

const MAX_CHECKS: usize = 16;
const MAX_POINTER_BYTES: usize = 512;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Check {
    path: String,
    equals: Value,
}

pub(super) struct RuntimeCaptureChecks(Vec<Check>);

impl RuntimeCaptureChecks {
    pub(super) fn parse(params: &Value) -> Result<Self, String> {
        let Some(expect) = params.get("expect") else {
            return Ok(Self(Vec::new()));
        };
        let items = expect.as_array().ok_or("expect must be an array.")?;
        if items.is_empty() || items.len() > MAX_CHECKS {
            return Err(format!("expect must contain 1 to {MAX_CHECKS} checks."));
        }
        let checks: Vec<Check> = serde_json::from_value(expect.clone())
            .map_err(|error| format!("Invalid runtime expectation: {error}"))?;
        if checks
            .iter()
            .any(|check| !check.path.starts_with('/') || check.path.len() > MAX_POINTER_BYTES)
        {
            return Err(
                "Each expectation path must be a nonempty JSON Pointer starting with '/'.".into(),
            );
        }
        Ok(Self(checks))
    }

    pub(super) fn evaluate(&self, report: &Value) -> Option<Value> {
        if self.0.is_empty() {
            return None;
        }
        let mut passed = true;
        let checks: Vec<_> = self
            .0
            .iter()
            .map(|check| {
                let actual = report.pointer(&check.path);
                let matches = actual == Some(&check.equals);
                passed &= matches;
                json!({
                    "path": check.path,
                    "passed": matches,
                    "present": actual.is_some(),
                    "expected": check.equals,
                    "actual": actual,
                })
            })
            .collect();
        Some(json!({"passed": passed, "checks": checks}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_report_field_does_not_satisfy_null_expectation() {
        let checks = RuntimeCaptureChecks::parse(&json!({"expect": [
            {"path": "/gameplay/finished", "equals": true},
            {"path": "/gameplay/missing", "equals": null}
        ]}))
        .unwrap();
        let verdict = checks
            .evaluate(&json!({"gameplay": {"finished": true}}))
            .unwrap();
        assert_eq!(verdict["passed"], false);
        assert_eq!(verdict["checks"][0]["passed"], true);
        assert_eq!(verdict["checks"][1]["present"], false);
    }
}
