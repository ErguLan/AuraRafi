//! One isolated scene transaction at a time. The worker never owns the live
//! document, a window, a GPU resource or the editor history.
use super::*;
use winit::event_loop::EventLoopProxy;

struct Prepared {
    scene: SceneGraph,
    selection: Vec<SceneNodeId>,
    response: EngineCommandResponse,
    ledger: TransactionLedger,
    fingerprint: Option<u64>,
}

pub(crate) struct PendingBatch {
    command: Option<PendingAttachedCommand>,
    receiver: mpsc::Receiver<Option<Prepared>>,
    project: PathBuf,
    document: u64,
    revision: u64,
    selection: Vec<SceneNodeId>,
}

fn isolated_operations(request: &EngineCommandRequest) -> bool {
    request.name == "game.batch"
        && request
            .params
            .get("operations")
            .and_then(Value::as_array)
            .is_some_and(|ops| {
                (16..=512).contains(&ops.len())
                    && ops.iter().all(|op| {
                        matches!(
                            op.get("name").and_then(Value::as_str),
                            Some(
                                "game.add"
                                    | "game.move"
                                    | "game.update"
                                    | "scene_create"
                                    | "scene_update"
                            )
                        )
                    })
            })
}

impl PendingBatch {
    pub(crate) fn start(
        commands: &mut Vec<PendingAttachedCommand>,
        project: &Project,
        runtime: &NativeEditorRuntime,
        scene: &SceneGraph,
        ledger: &TransactionLedger,
        proxy: &EventLoopProxy<()>,
    ) -> Option<Self> {
        let request = &commands.first()?.request;
        if project.project_type != ProjectType::Game || !isolated_operations(request) {
            return None;
        }
        let fork = ledger.fork_new_command(request.idempotency_key.as_deref())?;
        let request = request.clone();
        let proxy = proxy.clone();
        let assets_root = Some(project.path.join("assets"));
        let selected = runtime.game_viewport().selected.clone();
        let mut selection = SceneSelectionState {
            selected_node: selected.first().copied(),
            selected_nodes: selected.clone(),
        };
        let mut staged = scene.clone();
        let (sender, receiver) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("raf-scene-batch".into())
            .spawn(move || {
                let prepared = catch_unwind(AssertUnwindSafe(move || {
                    let mut viewport = HeadlessGameViewportPort::default();
                    viewport.set_selected_ids(selection.selected_nodes.clone());
                    let executor = NativeGameCommandExecutor {
                        scene: &mut staged,
                        selection: &mut selection,
                        viewport: &mut viewport,
                        assets_root,
                    };
                    let mut gateway = CommandGateway {
                        executor,
                        ledger: fork,
                    };
                    let response = gateway.execute(request);
                    let ledger = gateway.ledger;
                    let fingerprint = (response.ok && response.changed)
                        .then(|| crate::scene_history::scene_fingerprint(&staged));
                    Prepared {
                        scene: staged,
                        selection: selection.selected_nodes,
                        ledger,
                        response,
                        fingerprint,
                    }
                }))
                .ok();
                let _ = sender.send(prepared);
                let _ = proxy.send_event(());
            })
            .ok()?;
        Some(Self {
            command: Some(commands.remove(0)),
            receiver,
            project: project.path.clone(),
            document: scene.document_revision(),
            revision: ledger.revision(),
            selection: selected,
        })
    }

    pub(crate) fn poll(
        &mut self,
        host: &AttachedCommandHost,
        project: Option<&Project>,
        runtime: Option<&mut NativeEditorRuntime>,
        scene: &mut SceneGraph,
        ledger: &mut TransactionLedger,
    ) -> Option<AttachedPollResult> {
        let ready = match self.receiver.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => None,
            Ok(value) => value,
        };
        let command = self.command.take()?;
        let mut result = AttachedPollResult::default();
        let id = command.request.id;
        let conflict = || {
            EngineCommandResponse::error(
                id,
                "Revision conflict",
                "The editor changed during batch preparation. Refresh the scene and retry.",
            )
        };
        let mut response = match (ready, runtime) {
            (None, _) => {
                EngineCommandResponse::error(id, "Game batch", "Batch preparation failed.")
            }
            (Some(mut job), Some(runtime))
                if project.map(|p| &p.path) == Some(&self.project)
                    && scene.document_revision() == self.document
                    && ledger.revision() == self.revision =>
            {
                if !job.response.ok && job.response.changed {
                    EngineCommandResponse::error(
                        id,
                        "Game batch",
                        "Batch verification failed. No edits applied.",
                    )
                } else if !job.response.changed {
                    job.response
                } else if let Some(tx) = job
                    .response
                    .transaction_id
                    .filter(|tx| ledger.adopt_command(job.ledger, *tx))
                {
                    let before = std::mem::replace(scene, job.scene);
                    if runtime.game_viewport().selected == self.selection {
                        runtime.game_viewport_mut().set_selected_ids(job.selection);
                    }
                    if let Some(token) =
                        runtime.record_attached_scene_change(before, scene, ledger.revision(), true)
                    {
                        if ledger.attach_undo_token(tx, token) {
                            job.response.undo_token = Some(token);
                            job.response.undo_available = true;
                        }
                    }
                    result.changed = true;
                    result.document_fingerprint = job.fingerprint;
                    runtime.graphics_mut().request_frame(
                        raf_render::api_graphic_basic::FrameInvalidation::DOCUMENT
                            | raf_render::api_graphic_basic::FrameInvalidation::UI,
                    );
                    job.response
                } else {
                    conflict()
                }
            }
            _ => conflict(),
        };
        response.revision = ledger.revision();
        host.update_revision(response.revision);
        host.respond(command, response);
        Some(result)
    }
}
