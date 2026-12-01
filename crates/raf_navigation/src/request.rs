//! Budgeted, cancellable path-request queue.
//!
//! The budget is deterministic (request count plus A* expansions). Wall-clock
//! timing is deliberately not used so tests and replays stay reproducible.

use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::bake::NavDataSet;
use crate::config::NavProfileId;
use crate::error::{NavError, NavResult};
use crate::navmesh::NavMesh;
use crate::path::{NavPath, PathOptions};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct RequestId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum RequestPriority {
    Low,
    Normal,
    High,
    Critical,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PathRequestSpec {
    pub start: Vec3,
    pub goal: Vec3,
    pub profile: NavProfileId,
    pub options: PathOptions,
    pub priority: RequestPriority,
    /// Arbitrary caller tag for cancellation and grouping.
    pub tag: u64,
}

impl PathRequestSpec {
    pub fn new(profile: NavProfileId, start: Vec3, goal: Vec3) -> Self {
        Self {
            start,
            goal,
            profile,
            options: PathOptions::default(),
            priority: RequestPriority::Normal,
            tag: 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RequestResult {
    pub id: RequestId,
    pub path: Option<NavPath>,
    pub error: Option<String>,
    pub waited_ticks: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PathBudget {
    pub max_requests: usize,
    /// Total A* expansions allowed across all requests in one tick.
    pub max_expansions: u32,
}

impl Default for PathBudget {
    fn default() -> Self {
        Self {
            max_requests: 4,
            max_expansions: 200_000,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RequestMetrics {
    pub enqueued: u64,
    pub completed: u64,
    pub failed: u64,
    pub cancelled: u64,
    pub pending: usize,
    pub last_processed: usize,
    pub last_expansions: u32,
    pub total_wait_ticks: u64,
    pub average_wait_ticks: f32,
}

#[derive(Clone, Debug, PartialEq)]
struct QueuedRequest {
    id: RequestId,
    spec: PathRequestSpec,
    waited_ticks: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PathRequestQueue {
    pending: Vec<QueuedRequest>,
    next_id: u64,
    budget: PathBudget,
    metrics: RequestMetrics,
    cumulative_wait: u64,
}

impl Default for PathRequestQueue {
    fn default() -> Self {
        Self::new()
    }
}

impl PathRequestQueue {
    pub fn new() -> Self {
        Self {
            pending: Vec::new(),
            next_id: 1,
            budget: PathBudget::default(),
            metrics: RequestMetrics::default(),
            cumulative_wait: 0,
        }
    }

    pub fn with_budget(budget: PathBudget) -> Self {
        let mut queue = Self::new();
        queue.set_budget(budget);
        queue
    }

    pub fn set_budget(&mut self, budget: PathBudget) {
        self.budget = budget;
    }

    pub fn budget(&self) -> &PathBudget {
        &self.budget
    }

    pub fn metrics(&self) -> &RequestMetrics {
        &self.metrics
    }

    pub fn len(&self) -> usize {
        self.pending.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }

    pub fn enqueue(&mut self, spec: PathRequestSpec) -> NavResult<RequestId> {
        if !spec.start.is_finite() || !spec.goal.is_finite() {
            return Err(NavError::InvalidRequest(
                "path request endpoints must be finite".to_string(),
            ));
        }
        let id = RequestId(self.next_id);
        self.next_id += 1;
        self.pending.push(QueuedRequest {
            id,
            spec,
            waited_ticks: 0,
        });
        self.metrics.enqueued += 1;
        self.metrics.pending = self.pending.len();
        Ok(id)
    }

    pub fn cancel(&mut self, id: RequestId) -> bool {
        let previous = self.pending.len();
        self.pending.retain(|request| request.id != id);
        let removed = previous != self.pending.len();
        if removed {
            self.metrics.cancelled += 1;
            self.metrics.pending = self.pending.len();
        }
        removed
    }

    pub fn cancel_tag(&mut self, tag: u64) -> usize {
        let previous = self.pending.len();
        self.pending.retain(|request| request.spec.tag != tag);
        let removed = previous - self.pending.len();
        if removed > 0 {
            self.metrics.cancelled += removed as u64;
            self.metrics.pending = self.pending.len();
        }
        removed
    }

    /// Processes queued requests against one mesh. Requests for other profiles
    /// stay queued for [`Self::tick_data`].
    pub fn tick(&mut self, nav: &NavMesh) -> Vec<RequestResult> {
        self.run(NavSource::Single(nav))
    }

    /// Processes queued requests against every profile in a data set.
    pub fn tick_data(&mut self, data: &NavDataSet) -> Vec<RequestResult> {
        self.run(NavSource::Set(data))
    }

    fn run(&mut self, source: NavSource<'_>) -> Vec<RequestResult> {
        for request in &mut self.pending {
            request.waited_ticks = request.waited_ticks.saturating_add(1);
        }
        // Highest priority first, then oldest request id.
        self.pending.sort_by(|a, b| {
            b.spec
                .priority
                .cmp(&a.spec.priority)
                .then_with(|| a.id.cmp(&b.id))
        });

        let mut results = Vec::new();
        let mut expansions_used = 0u32;
        let mut processed = 0usize;
        let mut index = 0usize;
        while index < self.pending.len() {
            if processed >= self.budget.max_requests
                || expansions_used >= self.budget.max_expansions
            {
                break;
            }
            let request = &self.pending[index];
            let Some(nav) = source.mesh(request.spec.profile) else {
                index += 1;
                continue;
            };
            let mut options = request.spec.options.clone();
            let remaining = self.budget.max_expansions.saturating_sub(expansions_used);
            options.max_expansions = options.max_expansions.min(remaining.max(1));
            let path = nav.find_path_with(request.spec.start, request.spec.goal, &options);
            expansions_used = expansions_used.saturating_add(path.expanded);
            processed += 1;
            let request = self.pending.remove(index);
            self.cumulative_wait += request.waited_ticks as u64;
            let completed_ok = path.status != crate::path::PathStatus::Failed;
            if completed_ok {
                self.metrics.completed += 1;
            } else {
                self.metrics.failed += 1;
            }
            results.push(RequestResult {
                id: request.id,
                path: Some(path),
                error: None,
                waited_ticks: request.waited_ticks,
            });
        }

        self.metrics.pending = self.pending.len();
        self.metrics.last_processed = processed;
        self.metrics.last_expansions = expansions_used;
        self.metrics.total_wait_ticks = self.cumulative_wait;
        let finished = self.metrics.completed + self.metrics.failed;
        if finished > 0 {
            self.metrics.average_wait_ticks = self.cumulative_wait as f32 / finished as f32;
        }
        results
    }

    /// Queues a path and immediately runs it, respecting the current budget.
    pub fn immediate(
        &mut self,
        nav: &NavMesh,
        spec: PathRequestSpec,
    ) -> NavResult<Option<RequestResult>> {
        let id = self.enqueue(spec)?;
        let results = self.tick(nav);
        Ok(results.into_iter().find(|result| result.id == id))
    }
}

impl PathRequestQueue {
    pub fn pending_requests(&self) -> impl Iterator<Item = (RequestId, RequestPriority, u64)> + '_ {
        self.pending
            .iter()
            .map(|request| (request.id, request.spec.priority, request.spec.tag))
    }
}

enum NavSource<'a> {
    Single(&'a NavMesh),
    Set(&'a NavDataSet),
}

impl<'a> NavSource<'a> {
    fn mesh(&self, profile: NavProfileId) -> Option<&NavMesh> {
        match self {
            Self::Single(nav) if nav.profile.id == profile => Some(nav),
            Self::Single(_) => None,
            Self::Set(data) => data.mesh(profile),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bake::bake;
    use crate::config::{AgentProfile, BakeSettings};
    use crate::mesh::NavSourceGeometry;

    fn setup() -> NavMesh {
        let settings = BakeSettings::new(0.5, 4.0);
        let profile = AgentProfile::humanoid(NavProfileId(0));
        let mut geometry = NavSourceGeometry::new();
        geometry.add_ground_plane(Vec3::ZERO, 6.0, 6.0);
        let data = bake(&settings, std::slice::from_ref(&profile), &geometry, &[]).unwrap();
        data.mesh(profile.id).unwrap().clone()
    }

    #[test]
    fn budget_limits_requests_per_tick() {
        let nav = setup();
        let mut queue = PathRequestQueue::with_budget(PathBudget {
            max_requests: 2,
            max_expansions: 100_000,
        });
        for index in 0..5 {
            let offset = index as f32 * 0.1;
            queue
                .enqueue(PathRequestSpec::new(
                    nav.profile.id,
                    Vec3::new(-4.0 + offset, 0.0, -4.0),
                    Vec3::new(4.0, 0.0, 4.0),
                ))
                .unwrap();
        }
        let first = queue.tick(&nav);
        assert_eq!(first.len(), 2);
        assert_eq!(queue.len(), 3);
        let second = queue.tick(&nav);
        assert_eq!(second.len(), 2);
        let third = queue.tick(&nav);
        assert_eq!(third.len(), 1);
        assert!(queue.is_empty());
        assert_eq!(queue.metrics().completed, 5);
    }

    #[test]
    fn priority_and_cancellation_are_deterministic() {
        let nav = setup();
        let mut queue = PathRequestQueue::with_budget(PathBudget {
            max_requests: 1,
            max_expansions: 100_000,
        });
        let low = queue
            .enqueue(PathRequestSpec::new(
                nav.profile.id,
                Vec3::new(-4.0, 0.0, -4.0),
                Vec3::new(4.0, 0.0, 4.0),
            ))
            .unwrap();
        let mut high_spec = PathRequestSpec::new(
            nav.profile.id,
            Vec3::new(-4.0, 0.0, 4.0),
            Vec3::new(4.0, 0.0, -4.0),
        );
        high_spec.priority = RequestPriority::Critical;
        high_spec.tag = 7;
        let high = queue.enqueue(high_spec).unwrap();
        assert!(queue.cancel(low));
        let results = queue.tick(&nav);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].id, high);
        assert_eq!(queue.cancel_tag(7), 0);
    }
}
