//! Engine feature truth shared by CLI, MCP and the Agent.
//!
//! Command search alone cannot answer whether a renderer, script or runtime
//! capability exists. A missing command hit is not evidence that the feature
//! is absent. This inventory separates implemented, partial and absent
//! features, and reports whether the open project currently activates them.

use crate::environment::{EnvironmentSettings, LightingTechnology};
use serde_json::{json, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FeatureStatus {
    Implemented,
    Partial,
    Absent,
}

impl FeatureStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Implemented => "implemented",
            Self::Partial => "partial",
            Self::Absent => "absent",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct EngineFeature {
    pub id: &'static str,
    pub area: &'static str,
    pub status: FeatureStatus,
    pub terms: &'static [&'static str],
    pub summary: &'static str,
}

const FEATURES: &[EngineFeature] = &[
    EngineFeature {
        id: "pbr_microfacet",
        area: "render",
        status: FeatureStatus::Implemented,
        terms: &["pbr", "ggx", "brdf", "microfacet", "metallic", "roughness"],
        summary: "ApiGraphicBasic evaluates a microfacet surface with GGX distribution, Smith visibility and Schlick Fresnel. The classic path still uses a simplified specular lobe.",
    },
    EngineFeature {
        id: "normal_maps",
        area: "render",
        status: FeatureStatus::Implemented,
        terms: &["normal", "normal_map", "normalmap"],
        summary: "Material normal maps are sampled by the scene shader.",
    },
    EngineFeature {
        id: "ssao",
        area: "render",
        status: FeatureStatus::Implemented,
        terms: &["ssao", "ao", "occlusion", "contact"],
        summary: "Screen-space contact occlusion exists and stays off until the environment enables ssao.",
    },
    EngineFeature {
        id: "screen_gi",
        area: "render",
        status: FeatureStatus::Partial,
        terms: &["gi", "screen_gi", "indirect"],
        summary: "Screen-space indirect light exists and stays off until the environment enables screen_gi. It is an approximation, not a full dynamic GI solver.",
    },
    EngineFeature {
        id: "baked_gi",
        area: "render",
        status: FeatureStatus::Implemented,
        terms: &["baked", "lightmap", "bounce", "probe"],
        summary: "Baked lightmaps and reflection probes carry indirect light and reflections.",
    },
    EngineFeature {
        id: "planar_reflections",
        area: "render",
        status: FeatureStatus::Partial,
        terms: &["planar", "reflection", "reflections"],
        summary: "Planar floor reflections exist and stay off until planar_reflections is enabled. Off-screen objects are approximated.",
    },
    EngineFeature {
        id: "sky_reflections",
        area: "render",
        status: FeatureStatus::Implemented,
        terms: &["sky_reflections", "environment_reflection"],
        summary: "Sky and environment reflections exist and stay off until sky_reflections is enabled.",
    },
    EngineFeature {
        id: "mipmaps",
        area: "render",
        status: FeatureStatus::Partial,
        terms: &["mip", "mipmap", "mipmaps", "filtering"],
        summary: "Mipmapped sampling exists. Backend parity still differs, so a pixelated sign is a filtering or asset issue before it is a missing feature.",
    },
    EngineFeature {
        id: "anisotropy",
        area: "render",
        status: FeatureStatus::Implemented,
        terms: &["anisotropy", "anisotropic"],
        summary: "Anisotropic filtering is implemented. Confirm the active backend sampler before calling the feature missing.",
    },
    EngineFeature {
        id: "instancing_batching",
        area: "render",
        status: FeatureStatus::Implemented,
        terms: &["instance", "instancing", "batch", "batching", "draw_calls"],
        summary: "Scene draws are instanced and batched. A draw-call count is a measurement, not proof that batching is absent.",
    },
    EngineFeature {
        id: "retained_packets",
        area: "render",
        status: FeatureStatus::Implemented,
        terms: &["packet", "rebuild", "retained", "dirty"],
        summary: "Retained scene packets are reused when the structural hash is unchanged. Rebuild counts must be diagnosed, not treated as a missing cache.",
    },
    EngineFeature {
        id: "soft_particles",
        area: "render",
        status: FeatureStatus::Partial,
        terms: &["particle", "soft_particle", "particles"],
        summary: "Particles exist. Soft intersection against scene depth is only partial.",
    },
    EngineFeature {
        id: "toon",
        area: "render",
        status: FeatureStatus::Implemented,
        terms: &["toon", "cel"],
        summary: "Toon shading exists as an authored material path.",
    },
    EngineFeature {
        id: "webtoon_outline",
        area: "render",
        status: FeatureStatus::Absent,
        terms: &["webtoon", "outline", "contour"],
        summary: "A complete webtoon outline pass is not implemented.",
    },
    EngineFeature {
        id: "script_limits",
        area: "script",
        status: FeatureStatus::Implemented,
        terms: &["rhai", "script", "variable", "depth"],
        summary: "Rhai currently caps variables and functions at 128, expression depth at 32, maps at 256 and arrays at 2048. These are real limits.",
    },
    EngineFeature {
        id: "runtime_observation",
        area: "runtime",
        status: FeatureStatus::Implemented,
        terms: &["runtime", "capture", "observation", "report"],
        summary: "runtime.state and runtime.capture observe the live or headless world. detail=full returns every entity and variable; detail=compact keeps the short sample.",
    },
];

pub fn features() -> &'static [EngineFeature] {
    FEATURES
}

pub fn search(query: &str) -> Vec<&'static EngineFeature> {
    let terms = query_terms(query);
    FEATURES
        .iter()
        .filter(|feature| {
            terms.is_empty()
                || terms.iter().any(|term| {
                    feature.id.contains(term)
                        || feature.area.contains(term)
                        || feature.summary.to_ascii_lowercase().contains(term)
                        || feature
                            .terms
                            .iter()
                            .any(|candidate| *candidate == term || candidate.contains(term))
                })
        })
        .collect()
}

pub fn inventory_json(query: &str, environment: Option<&EnvironmentSettings>) -> Value {
    let matches = search(query);
    json!({
        "ok": true,
        "query": query,
        "rule": "A command search with zero hits does not prove a feature is missing. Use this inventory. implemented means the engine has the path; active reports whether the open project currently turns it on.",
        "features": matches.iter().map(|feature| feature_json(feature, environment)).collect::<Vec<_>>(),
        "limits": limits_json(),
        "returned": matches.len(),
    })
}

pub fn limits_json() -> Value {
    json!({
        "script_max_variables": 128,
        "script_max_functions": 128,
        "script_max_expr_depth": 32,
        "script_max_call_levels": 32,
        "script_max_map_size": 256,
        "script_max_array_size": 2048,
        "script_budget_ms_default": 10,
        "script_budget_ms_cap": 100,
        "observation_default_detail": "full",
        "observation_compact_entities": 32,
        "observation_compact_variables": 64,
        "capture_timeout_seconds_default_floor": 120,
        "capture_frames_max": 100000,
        "error_policy_default": "pause",
    })
}

fn feature_json(feature: &EngineFeature, environment: Option<&EnvironmentSettings>) -> Value {
    json!({
        "id": feature.id,
        "area": feature.area,
        "status": feature.status.as_str(),
        "active": feature_active(feature.id, environment),
        "summary": feature.summary,
    })
}

fn feature_active(id: &str, environment: Option<&EnvironmentSettings>) -> Value {
    let Some(environment) = environment else {
        return Value::Null;
    };
    let active = match id {
        "pbr_microfacet" => environment.technology == LightingTechnology::OptimizedImproved,
        "ssao" => environment.ssao,
        "screen_gi" => environment.screen_gi,
        "planar_reflections" => environment.planar_reflections,
        "sky_reflections" => environment.sky_reflections,
        "normal_maps" | "baked_gi" | "mipmaps" | "anisotropy" | "instancing_batching"
        | "retained_packets" | "toon" | "script_limits" | "runtime_observation" => true,
        "soft_particles" => true,
        "webtoon_outline" => false,
        _ => return Value::Null,
    };
    json!(active)
}

fn query_terms(query: &str) -> Vec<String> {
    query
        .split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
        .map(str::trim)
        .filter(|term| !term.is_empty())
        .map(|term| term.to_ascii_lowercase())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pbr_search_finds_the_implemented_microfacet_path() {
        let hits = search("pbr");
        assert!(hits.iter().any(|feature| feature.id == "pbr_microfacet"));
        assert_eq!(
            hits.iter()
                .find(|feature| feature.id == "pbr_microfacet")
                .map(|feature| feature.status),
            Some(FeatureStatus::Implemented)
        );
    }

    #[test]
    fn missing_command_words_do_not_hide_absent_outline() {
        let hits = search("webtoon");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].status, FeatureStatus::Absent);
    }
}
