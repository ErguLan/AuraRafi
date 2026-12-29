use super::*;

pub(super) struct NativeGameCommandExecutor<'a> {
    pub(super) scene: &'a mut SceneGraph,
    pub(super) selection: &'a mut SceneSelectionState,
    pub(super) viewport: &'a mut dyn GameViewportPort,
    pub(super) assets_root: Option<std::path::PathBuf>,
}

pub(super) struct NativeElectronicsCommandExecutor<'a> {
    pub(super) editor: &'a mut NativeElectronicsEditor,
}

pub(super) struct NativeElectronicsUiCommandExecutor<'a> {
    pub(super) editor: &'a mut NativeElectronicsEditor,
}
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct AttachedPollResult {
    pub changed: bool,
    pub document_saved: bool,
    pub project_settings_changed: bool,
    pub open_project: Option<PathBuf>,
    pub close_project: bool,
    /// Session the application still has to mount in its live document.
    pub session_switch: Option<AttachedSessionSwitch>,
    /// Fingerprint of the final scene when this packet changed it. Computed
    /// once per packet, not once per command, and reused by the ledger.
    pub document_fingerprint: Option<u64>,
}
