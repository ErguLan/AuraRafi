//! Data-driven first-turn build contract.
//!
//! The JSON asset is code-owned, versioned and parsed at runtime. It only
//! activates for a new Agent Build session seeded from the Hub, and it gates
//! the Done boundary on real tool receipts instead of prompt suggestions.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const BUILD_CONTRACT_JSON: &str = include_str!("../../../assets/agents/build_contract.json");

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContractStep {
    pub id: String,
    pub tools: Vec<String>,
    #[serde(default = "default_minimum")]
    pub minimum: usize,
    pub label_key: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BuildContract {
    pub version: u32,
    #[serde(default = "default_gate_prompts")]
    pub max_gate_prompts: usize,
    pub steps: Vec<ContractStep>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ChecklistItem {
    pub id: String,
    pub label_key: String,
    pub completed: bool,
    pub count: usize,
    pub minimum: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BuildContractState {
    contract: Option<BuildContract>,
    hits: BTreeMap<String, BTreeSet<String>>,
    gate_prompts: usize,
}

impl BuildContractState {
    pub fn activate(&mut self, contract: BuildContract) {
        self.contract = Some(contract);
        self.hits.clear();
        self.gate_prompts = 0;
    }

    pub fn is_active(&self) -> bool {
        self.contract.is_some()
    }

    pub fn reset_reminders(&mut self) {
        self.gate_prompts = 0;
    }

    pub fn observe(&mut self, tool: &str, arguments: &serde_json::Value, data: &serde_json::Value) {
        let hit = if tool == "viewport_capture" {
            if !data["visual_evidence"]
                .as_array()
                .is_some_and(|images| !images.is_empty())
            {
                return;
            }
            let view = arguments["preset"]
                .as_str()
                .or_else(|| arguments["view"].as_str())
                .unwrap_or("current");
            format!("{tool}:{view}")
        } else {
            tool.to_string()
        };
        let Some(contract) = self.contract.as_ref() else {
            return;
        };
        for step in &contract.steps {
            if step.tools.iter().any(|candidate| candidate == tool) {
                self.hits
                    .entry(step.id.clone())
                    .or_default()
                    .insert(hit.clone());
            }
        }
    }

    pub fn missing(&self) -> Vec<&ContractStep> {
        let Some(contract) = self.contract.as_ref() else {
            return Vec::new();
        };
        contract
            .steps
            .iter()
            .filter(|step| self.hits.get(&step.id).map_or(0, BTreeSet::len) < step.minimum)
            .collect()
    }

    pub fn is_complete(&self) -> bool {
        self.contract.is_some() && self.missing().is_empty()
    }

    /// Prompt fragment injected into the first turn. It names the required
    /// tools explicitly and is not a user-visible document.
    pub fn prompt(&self, language: crate::Language) -> Option<String> {
        let contract = self.contract.as_ref()?;
        if self.is_complete() {
            return None;
        }
        let steps = contract
            .steps
            .iter()
            .map(|step| {
                format!(
                    "{} ({})",
                    crate::i18n::t(&step.label_key, language),
                    step.tools.join(", ")
                )
            })
            .collect::<Vec<_>>()
            .join("; ");
        Some(crate::i18n::t("agent.contract.prompt", language).replace("{steps}", &steps))
    }

    pub fn checklist(&self) -> Vec<ChecklistItem> {
        let Some(contract) = self.contract.as_ref() else {
            return Vec::new();
        };
        contract
            .steps
            .iter()
            .map(|step| {
                let count = self.hits.get(&step.id).map_or(0, BTreeSet::len);
                ChecklistItem {
                    id: step.id.clone(),
                    label_key: step.label_key.clone(),
                    completed: count >= step.minimum,
                    count,
                    minimum: step.minimum,
                }
            })
            .collect()
    }

    /// Returns the next contract demand while the run still has reminders
    /// left. The caller injects it as a system message at the Done boundary.
    pub fn gate_demand(&mut self, language: crate::Language) -> Option<String> {
        let contract = self.contract.as_ref()?;
        if self.gate_prompts >= contract.max_gate_prompts {
            return None;
        }
        // Own the labels/tools before advancing the counter: `missing()`
        // borrows the contract and would otherwise keep `self` borrowed.
        let missing = self
            .missing()
            .into_iter()
            .map(|step| (step.label_key.clone(), step.tools.clone()))
            .collect::<Vec<_>>();
        if missing.is_empty() {
            return None;
        }
        self.gate_prompts += 1;
        let steps = missing
            .iter()
            .map(|(label_key, tools)| {
                let label = crate::i18n::t(label_key, language);
                let tools = tools.join(", ");
                format!("{label} ({tools})")
            })
            .collect::<Vec<_>>()
            .join("; ");
        Some(crate::i18n::t("agent.contract.gate", language).replace("{steps}", &steps))
    }
}

pub fn load() -> Option<BuildContractState> {
    let contract: BuildContract = match serde_json::from_str(BUILD_CONTRACT_JSON) {
        Ok(contract) => contract,
        Err(error) => {
            tracing::warn!(%error, "build contract JSON is invalid");
            return None;
        }
    };
    if contract.steps.is_empty() {
        return None;
    }
    let mut state = BuildContractState::default();
    state.activate(contract);
    Some(state)
}

fn default_minimum() -> usize {
    1
}

fn default_gate_prompts() -> usize {
    2
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn harness_contract_requires_distinct_script_tools_and_capture_views() {
        let mut state = load().unwrap();
        for _ in 0..3 {
            state.observe("script_validate", &json!({}), &json!({"status":"ready"}));
            state.observe(
                "viewport_capture",
                &json!({"view":"front"}),
                &json!({"visual_evidence":[{"file":"front.png"}]}),
            );
        }
        let checklist = state.checklist();
        for id in ["scripting", "captures"] {
            let step = checklist.iter().find(|step| step.id == id).unwrap();
            assert_eq!(step.count, 1);
            assert!(!step.completed);
        }
        state.observe("script_write", &json!({}), &json!({}));
        state.observe("script_attach", &json!({}), &json!({}));
        state.observe(
            "viewport_capture",
            &json!({"view":"top"}),
            &json!({"visual_evidence":[{"file":"top.png"}]}),
        );
        assert!(state
            .checklist()
            .iter()
            .filter(|step| ["scripting", "captures"].contains(&step.id.as_str()))
            .all(|step| step.completed));
    }
}
