use super::*;

/// Off-main-thread runner for bounded headless player captures.
///
/// A capture spawns a child process and waits up to 120 s. Doing that inside
/// the attached command turn froze the editor window and starved the agent
/// provider stream. The worker owns the wait; the UI only snapshots the inputs.
pub(super) struct HeadlessRuntimeJob {
    pub(super) request: EngineCommandRequest,
    pub(super) project: Project,
    pub(super) scene: SceneGraph,
    pub(super) node_graph: Option<raf_nodes::NodeGraph>,
    pub(super) session: Option<ProjectSession>,
    pub(super) cancelled: Option<Arc<AtomicBool>>,
    pub(super) settings: EngineSettings,
    pub(super) revision: u64,
    pub(super) language: Language,
    pub(super) responder: Sender<EngineCommandResponse>,
}
pub(super) struct RuntimeCaptureIdentity<'a> {
    pub(super) id: raf_core::CommandId,
    pub(super) revision: u64,
    pub(super) session: Option<&'a ProjectSession>,
    pub(super) cancelled: Option<&'a AtomicBool>,
}
