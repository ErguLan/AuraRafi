use super::*;

impl ParsedCommandExecutor for NativeElectronicsUiCommandExecutor<'_> {
    fn execute_parsed(&mut self, command: &ParsedCommand) -> CommandOutput {
        let ui_command = command
            .structured_arg("ui_command")
            .and_then(Value::as_str)
            .unwrap_or_else(|| command.raw.trim_start_matches('/'));
        match ui_command {
            "electronics.analysis.drc" => {
                self.editor.start_drc_analysis();
                return CommandOutput::changed(
                    "Electronics DRC",
                    vec!["DRC started in the background".to_string()],
                    serde_json::json!({"ok": true, "command": command.name, "status": "running"}),
                );
            }
            "electronics.analysis.simulation" => {
                self.editor.start_simulation_analysis();
                return CommandOutput::changed(
                    "Electronics simulation",
                    vec!["DC simulation started in the background".to_string()],
                    serde_json::json!({"ok": true, "command": command.name, "status": "running"}),
                );
            }
            "electronics.analysis.cancel" => {
                self.editor.cancel_analysis();
                return CommandOutput::changed(
                    "Electronics analysis",
                    vec!["Analysis cancellation requested".to_string()],
                    serde_json::json!({"ok": true, "command": command.name, "status": "cancelled"}),
                );
            }
            _ => {}
        }
        if ui_command == "electronics.fabrication.deliver" {
            let Some(folder) = crate::folder_picker::pick_output_folder(&t(
                "electronics.fabrication.deliver",
                self.editor.language(),
            )) else {
                return CommandOutput::info(
                    "PCB",
                    Vec::new(),
                    serde_json::json!({"ok":true,"cancelled":true}),
                );
            };
            return match self.editor.deliver_fabrication_zip(&folder) {
                Ok(path) => CommandOutput::info(
                    "PCB",
                    vec![path.display().to_string()],
                    serde_json::json!({"ok":true,"path":path}),
                ),
                Err(error) => CommandOutput::error("PCB", error),
            };
        }
        if ui_command == "electronics.fabrication.export" {
            return match self.editor.export_physical_pcb() {
                Ok(path) => CommandOutput::info(
                    "PCB manufacturing files",
                    vec![path.display().to_string()],
                    serde_json::json!({"ok":true,"path":path,"format":"gerber-excellon","assembly_ready":false}),
                ),
                Err(error) => CommandOutput::error("PCB manufacturing files", error),
            };
        }
        if let Some(payload) = ui_command.strip_prefix("electronics.footprint.assign_for:") {
            return match self.editor.execute_footprint_assignment(payload) {
                Ok(changed) => {
                    let mut output = CommandOutput::info(
                        "PCB footprint",
                        Vec::new(),
                        serde_json::json!({"ok":true}),
                    );
                    output.changed = changed;
                    output
                }
                Err(error) => CommandOutput::error("PCB footprint", error),
            };
        }
        if self.editor.apply_ui_command(ui_command) {
            CommandOutput::changed(
                "Electronics UI command",
                vec![format!("Applied {ui_command}")],
                serde_json::json!({"ok": true, "command": ui_command}),
            )
        } else {
            CommandOutput::error(
                "Electronics UI command",
                format!("Unknown native Electronics UI command: {ui_command}"),
            )
        }
    }
}

pub(crate) fn execute_native_ui_intent(
    editor: &mut NativeElectronicsEditor,
    ledger: &mut TransactionLedger,
    command_name: &str,
) -> EngineCommandResponse {
    let executor = NativeElectronicsUiCommandExecutor { editor };
    let mut gateway = CommandGateway {
        executor,
        ledger: std::mem::take(ledger),
    };
    let response = gateway.execute(EngineCommandRequest::new(
        // Names carry verbs; data stays in structured arguments so spaces,
        // Unicode and capitalization in document identities survive transport.
        command_name.split(':').next().unwrap_or(command_name),
        serde_json::json!({"ui_command": command_name}),
        CommandSource::RafUi,
    ));
    *ledger = gateway.ledger;
    response
}
