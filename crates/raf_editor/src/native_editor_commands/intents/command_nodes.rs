use super::*;

pub(super) fn handle_command(
    command: &String,
    runtime: &mut NativeEditorRuntime,
    _scene: &mut SceneGraph,
    _project: Option<&Project>,
    console_outputs: &mut Vec<CommandOutput>,
) -> bool {
    if let Some(raw) = command.strip_prefix("nodes.add.at:") {
        // Quick-add from the canvas palette: the spawn point is
        // already in world units and snapped by the host. This must
        // be tested before the plain `nodes.add.` prefix.
        let mut parts = raw.split(':');
        let (Some(slug), Some(raw_x), Some(raw_y)) = (parts.next(), parts.next(), parts.next())
        else {
            return true;
        };
        if let (Some(mut node), (Ok(x), Ok(y))) = (
            raf_nodes::catalog::create(slug),
            (raw_x.trim().parse::<f32>(), raw_y.trim().parse::<f32>()),
        ) {
            if x.is_finite() && y.is_finite() {
                node.position = [x, y];
            }
            runtime.add_graph_node(node);
        }
        return true;
    }
    if let Some(slug) = command.strip_prefix("nodes.add.") {
        if let Some(node) = raf_nodes::catalog::create(slug) {
            runtime.add_graph_node(node);
        }
        return true;
    }
    if let Some(raw) = command.strip_prefix("nodes.connect:") {
        let mut parts = raw.splitn(4, ':');
        let (
            Some(raw_first_node),
            Some(raw_first_pin),
            Some(raw_second_node),
            Some(raw_second_pin),
        ) = (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return true;
        };
        let parsed = (
            uuid::Uuid::parse_str(raw_first_node),
            uuid::Uuid::parse_str(raw_first_pin),
            uuid::Uuid::parse_str(raw_second_node),
            uuid::Uuid::parse_str(raw_second_pin),
        );
        if let (Ok(first_node), Ok(first_pin), Ok(second_node), Ok(second_pin)) = parsed {
            if let Err(error) = runtime.connect_graph_pins(
                raf_nodes::NodeId(first_node),
                first_pin,
                raf_nodes::NodeId(second_node),
                second_pin,
            ) {
                tracing::warn!(%error, "native node connection rejected");
            }
        }
        return true;
    }
    if let Some(raw) = command.strip_prefix("nodes.disconnect.") {
        if let Ok(connection_id) = uuid::Uuid::parse_str(raw) {
            runtime.disconnect_graph_connection(connection_id);
        }
        return true;
    }
    if let Some(raw) = command.strip_prefix("nodes.disconnect_all.") {
        if let Ok(node_id) = uuid::Uuid::parse_str(raw) {
            let node_id = raf_nodes::NodeId(node_id);
            let connections_to_remove: Vec<uuid::Uuid> = runtime
                .node_graph()
                .connections
                .iter()
                .filter(|c| c.from_node == node_id || c.to_node == node_id)
                .map(|c| c.id)
                .collect();
            for conn_id in connections_to_remove {
                runtime.disconnect_graph_connection(conn_id);
            }
        }
        return true;
    }
    if let Some(raw) = command.strip_prefix("nodes.duplicate.") {
        if let Ok(node_id) = uuid::Uuid::parse_str(raw) {
            let node_id = raf_nodes::NodeId(node_id);
            if let Some(node) = runtime.node_graph().node(node_id).cloned() {
                let mut duplicate = node.clone();
                duplicate.id = raf_nodes::NodeId::new();
                duplicate.position = [node.position[0] + 28.0, node.position[1] + 28.0];
                for pin in &mut duplicate.pins {
                    pin.id = uuid::Uuid::new_v4();
                }
                runtime.add_graph_node(duplicate);
            }
        }
        return true;
    }
    if let Some(raw) = command.strip_prefix("nodes.property.set:") {
        let mut parts = raw.splitn(3, ':');
        let (Some(raw_node), Some(key), Some(value)) = (parts.next(), parts.next(), parts.next())
        else {
            return true;
        };
        if let Ok(node_id) = uuid::Uuid::parse_str(raw_node) {
            runtime.update_graph_node_property(raf_nodes::NodeId(node_id), key, value);
        }
        return true;
    }
    if let Some(raw) = command.strip_prefix("nodes.drag.start:") {
        let mut parts = raw.split(':');
        let (Some(raw_id), Some(raw_x), Some(raw_y)) = (parts.next(), parts.next(), parts.next())
        else {
            return true;
        };
        if let (Ok(id), Ok(x), Ok(y)) = (
            uuid::Uuid::parse_str(raw_id),
            raw_x.parse::<f32>(),
            raw_y.parse::<f32>(),
        ) {
            runtime.begin_graph_node_drag(raf_nodes::NodeId(id), [x, y]);
        }
        return true;
    }
    if let Some(raw) = command.strip_prefix("nodes.drag.move:") {
        let mut parts = raw.split(':');
        let (Some(raw_id), Some(raw_x), Some(raw_y)) = (parts.next(), parts.next(), parts.next())
        else {
            return true;
        };
        if let (Ok(id), Ok(x), Ok(y)) = (
            uuid::Uuid::parse_str(raw_id),
            raw_x.parse::<f32>(),
            raw_y.parse::<f32>(),
        ) {
            runtime.move_graph_node_drag(raf_nodes::NodeId(id), [x, y]);
        }
        return true;
    }
    if command == "nodes.drag.end" {
        runtime.end_graph_node_drag();
        return true;
    }
    if let Some(raw_id) = command.strip_prefix("nodes.select.") {
        if let Ok(id) = uuid::Uuid::parse_str(raw_id) {
            runtime.select_graph_node(raf_nodes::NodeId(id));
        }
        return true;
    }
    if let Some(raw_id) = command.strip_prefix("nodes.delete.") {
        if let Ok(id) = uuid::Uuid::parse_str(raw_id) {
            runtime.delete_graph_node(raf_nodes::NodeId(id));
        }
        return true;
    }
    if command == "nodes.new-graph" {
        runtime.reset_graph();
        return true;
    }
    if command == "nodes.undo" {
        runtime.undo_node_graph();
        return true;
    }
    if command == "nodes.redo" {
        runtime.redo_node_graph();
        return true;
    }
    if command == "nodes.clear-selection" {
        runtime.clear_graph_selection();
        return true;
    }
    if command == "nodes.compile" {
        let success = runtime.validate_node_graph();
        if success {
            match raf_nodes::runtime_compiler::to_rhai(runtime.node_graph()).and_then(|source| {
                let engine = raf_script::backends::rhai_backend::create_engine(100_000);
                raf_script::backends::rhai_backend::compile_source(
                    &engine,
                    "session:nodes",
                    &source,
                )
                .map(|_| source)
                .map_err(|e| e.to_string())
            }) {
                Ok(source) => console_outputs.push(CommandOutput::info(
                    "Nodes",
                    vec!["Runtime graph compiled; Play will execute this snapshot.".into()],
                    serde_json::json!({"source":source}),
                )),
                Err(error) => console_outputs.push(CommandOutput::error("Nodes runtime", error)),
            }
        }
        tracing::info!(
            nodes = runtime.node_graph().nodes.len(),
            links = runtime.node_graph().connections.len(),
            success,
            "native node graph validation requested"
        );
        return true;
    }
    false
}
