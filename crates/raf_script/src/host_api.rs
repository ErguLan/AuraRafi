//! The ScriptContext: the single entry point for all script execution.
//!
//! Every tier (Rhai, WASM, Visual Nodes) receives a `&mut ScriptContext`
//! and calls the same Host API functions. No tier touches `SceneGraph`
//! directly.
//!
//! Construction is the responsibility of the (future) `ScriptRuntime`
//! system in the editor or standalone runtime. The context is built
//! per-frame from live engine state.

use raf_core::scene::graph::SceneNodeId;
use raf_core::scene::SceneGraph;

use crate::errors::ScriptError;
use crate::node_handle::NodeHandle;
use crate::value::ScriptValue;
use crate::ScriptResult;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

/// Snapshot of input state for one frame. Filled by the editor/runtime
/// from the host window's input events. Engine-agnostic: does not depend
/// on a particular UI or window framework.
#[derive(Debug, Clone, Default)]
pub struct InputSnapshot {
    /// Keys currently held down, normalized to lowercase strings
    /// (e.g. "w", "space", "ctrl", "shift").
    pub keys_held: Vec<String>,
    /// Keys pressed this frame (edge-triggered).
    pub keys_pressed: Vec<String>,
    pub keys_released: Vec<String>,
    /// Mouse buttons held (0=left, 1=right, 2=middle).
    pub mouse_held: Vec<i32>,
    pub mouse_pressed: Vec<i32>,
    pub mouse_released: Vec<i32>,
    pub mouse_position: Option<[f32; 2]>,
    pub mouse_delta: [f32; 2],
    pub mouse_relative: [f32; 2],
    pub mouse_wheel: [f32; 2],
    pub axes: std::collections::BTreeMap<String, f32>,
    pub keyboard_blocked: bool,
    pub pointer_blocked: bool,
}

impl InputSnapshot {
    pub fn clear_edges(&mut self) {
        self.keys_pressed.clear();
        self.keys_released.clear();
        self.mouse_pressed.clear();
        self.mouse_released.clear();
        self.mouse_delta = [0.0; 2];
        self.mouse_relative = [0.0; 2];
        self.mouse_wheel = [0.0; 2];
        self.axes.clear();
    }
    pub fn suppress_pointer(&mut self) {
        self.pointer_blocked = true;
        self.mouse_held.clear();
        self.mouse_pressed.clear();
        self.mouse_released.clear();
        self.mouse_position = None;
        self.mouse_delta = [0.0; 2];
        self.mouse_relative = [0.0; 2];
        self.mouse_wheel = [0.0; 2];
    }
    /// Keeps the world pointer alive when a retained surface only hovers.
    ///
    /// The primary button belongs to the interface, but focus bindings and
    /// camera steering still need the secondary button and the pointer delta.
    pub fn suppress_primary_pointer(&mut self) {
        self.mouse_held.retain(|label| *label != 0);
        self.mouse_pressed.retain(|label| *label != 0);
        self.mouse_released.retain(|label| *label != 0);
    }
    pub fn suppress_keyboard(&mut self) {
        self.keyboard_blocked = true;
        self.keys_held.clear();
        self.keys_pressed.clear();
        self.keys_released.clear();
    }
    /// Accumulate edges until the next simulation tick, with a hard bound.
    pub fn accumulate_edges(&mut self, next: &Self) {
        fn merge<T: PartialEq + Clone>(to: &mut Vec<T>, from: &[T]) {
            for value in from.iter().take(128) {
                if to.len() < 128 && !to.contains(value) {
                    to.push(value.clone());
                }
            }
        }
        merge(&mut self.keys_pressed, &next.keys_pressed);
        merge(&mut self.keys_released, &next.keys_released);
        merge(&mut self.mouse_pressed, &next.mouse_pressed);
        merge(&mut self.mouse_released, &next.mouse_released);
        for axis in 0..2 {
            self.mouse_delta[axis] =
                (self.mouse_delta[axis] + next.mouse_delta[axis]).clamp(-1e6, 1e6);
            self.mouse_relative[axis] =
                (self.mouse_relative[axis] + next.mouse_relative[axis]).clamp(-1e6, 1e6);
            self.mouse_wheel[axis] =
                (self.mouse_wheel[axis] + next.mouse_wheel[axis]).clamp(-1e6, 1e6);
        }
    }
    pub fn binding_held(&self, name: &str) -> bool {
        if let Some(button) = name.strip_prefix("mouse:").and_then(|s| s.parse().ok()) {
            self.is_mouse_held(button)
        } else {
            self.is_key_held(name)
        }
    }
    pub fn binding_pressed(&self, name: &str) -> bool {
        if let Some(button) = name.strip_prefix("mouse:").and_then(|s| s.parse().ok()) {
            self.mouse_pressed.contains(&button)
        } else {
            self.was_key_pressed(name)
        }
    }
    pub fn binding_released(&self, name: &str) -> bool {
        if let Some(button) = name.strip_prefix("mouse:").and_then(|s| s.parse().ok()) {
            self.mouse_released.contains(&button)
        } else {
            self.keys_released
                .iter()
                .any(|k| k.eq_ignore_ascii_case(name))
        }
    }
    /// Check if a key is currently held.
    pub fn is_key_held(&self, key: &str) -> bool {
        let lower = key.to_lowercase();
        self.keys_held.iter().any(|k| *k == lower)
    }

    /// Check if a key was pressed this frame (edge).
    pub fn was_key_pressed(&self, key: &str) -> bool {
        let lower = key.to_lowercase();
        self.keys_pressed.iter().any(|k| *k == lower)
    }

    /// Check if a mouse button is held.
    pub fn is_mouse_held(&self, button: i32) -> bool {
        self.mouse_held.iter().any(|&b| b == button)
    }
}

/// Queue of audio commands produced by scripts during a frame.
/// Drained by the (future) audio system after script execution.
#[derive(Debug, Clone, Default)]
pub struct AudioCommandQueue {
    pub commands: Vec<AudioCommand>,
}

#[derive(Debug, Clone)]
pub struct ScriptEvent {
    pub name: String,
    pub target: Option<NodeHandle>,
    pub value: ScriptValue,
}
#[derive(Debug, Clone)]
pub struct ScriptTimer {
    /// Runtime elapsed seconds (simulation time) at which the event fires.
    pub at_seconds: f64,
    pub name: String,
    pub value: ScriptValue,
}
#[derive(Debug, Clone, Default)]
pub struct ScriptEventQueue {
    pub events: Vec<ScriptEvent>,
    /// Delayed events scheduled by scripts; released at the next fixed dispatch.
    pub timers: Vec<ScriptTimer>,
    /// Shared per-runtime state readable and writable from helper functions.
    pub state: std::collections::BTreeMap<String, ScriptValue>,
}

/// A single audio command emitted by a script.
#[derive(Debug, Clone)]
pub enum AudioCommand {
    Play {
        name: String,
    },
    Stop {
        name: String,
    },
    StopAll,
    SetVolume {
        name: String,
        volume: f32,
    },
    SetBusVolume {
        bus: raf_core::scene::AudioBus,
        volume: f32,
    },
}

#[cfg(test)]
mod mesh_tests {
    use super::*;
    use crate::host_api::ScriptEventQueue;
    use crate::{AudioCommandQueue, InputSnapshot, TimeInfo};
    use raf_core::scene::{EditableMeshData, Primitive, SceneGraph};

    fn context(scene: &mut SceneGraph, run: impl FnOnce(&mut ScriptContext<'_>)) {
        let mut view = crate::view::RuntimeViewState::default();
        let input = InputSnapshot::default();
        let mut audio = AudioCommandQueue::default();
        let mut events = ScriptEventQueue::default();
        run(&mut ScriptContext {
            scene,
            view: &mut view,
            input: &input,
            audio: &mut audio,
            events: &mut events,
            time: TimeInfo::default(),
            instance_id: 1,
            owner: None,
            behavior_source: None,
            entity_limit: 100,
            cancellation: None,
            deadline: None,
            navigation: None,
        });
    }

    #[test]
    fn rhai_style_mesh_operations_mutate_persisted_topology() {
        let mut scene = SceneGraph::new();
        let id = scene.add_root_with_primitive("Block", Primitive::Cube);
        if let Some(node) = scene.get_mut(id) {
            node.editable_mesh = Some(
                EditableMeshData::box_mesh(glam::Vec3::splat(-0.5), glam::Vec3::splat(0.5))
                    .expect("box mesh"),
            );
        }
        context(&mut scene, |ctx| {
            let handle = NodeHandle::scoped(id, ctx);
            assert_eq!(ctx.mesh_vertex_count(handle).unwrap(), 8);
            ctx.mesh_set_vertex(handle, 0, 1.0, 2.0, 3.0)
                .expect("set vertex");
            assert_eq!(
                ctx.mesh_vertex(handle, 0).expect("vertex"),
                ScriptValue::Vec3([1.0, 2.0, 3.0])
            );
            let created = ctx.mesh_extrude(handle, 0, 0.25).expect("extrude");
            assert!(created >= 0);
            assert!(ctx.mesh_face_count(handle).unwrap() > 12);
            ctx.mesh_reset(handle).expect("reset");
            assert_eq!(ctx.mesh_face_count(handle).unwrap(), 0);
        });
        assert!(scene.get(id).unwrap().editable_mesh.is_none());
    }
}

#[cfg(test)]
mod audio_queue_tests {
    use super::*;

    #[test]
    fn bus_and_stop_all_commands_are_queued() {
        let mut queue = AudioCommandQueue::default();
        queue.set_bus_volume(raf_core::scene::AudioBus::Music, 0.4);
        queue.stop_all();
        assert!(matches!(
            queue.commands.as_slice(),
            [
                AudioCommand::SetBusVolume {
                    bus: raf_core::scene::AudioBus::Music,
                    volume
                },
                AudioCommand::StopAll
            ] if (*volume - 0.4).abs() < 1e-6
        ));
    }
}

impl AudioCommandQueue {
    pub fn play(&mut self, name: &str) {
        self.commands.push(AudioCommand::Play {
            name: name.to_string(),
        });
    }

    pub fn stop(&mut self, name: &str) {
        self.commands.push(AudioCommand::Stop {
            name: name.to_string(),
        });
    }

    pub fn set_volume(&mut self, name: &str, volume: f32) {
        self.commands.push(AudioCommand::SetVolume {
            name: name.to_string(),
            volume,
        });
    }

    pub fn stop_all(&mut self) {
        self.commands.push(AudioCommand::StopAll);
    }

    pub fn set_bus_volume(&mut self, bus: raf_core::scene::AudioBus, volume: f32) {
        self.commands
            .push(AudioCommand::SetBusVolume { bus, volume });
    }

    /// Drain all queued commands (called by the audio system after scripts run).
    pub fn drain(&mut self) -> Vec<AudioCommand> {
        std::mem::take(&mut self.commands)
    }
}

/// Time info for the current frame.
#[derive(Debug, Clone, Copy)]
pub struct TimeInfo {
    /// Seconds since the scene was loaded.
    pub elapsed: f32,
    /// Seconds since the last frame.
    pub delta_time: f32,
}

impl Default for TimeInfo {
    fn default() -> Self {
        Self {
            elapsed: 0.0,
            delta_time: 0.016,
        }
    }
}

/// The per-frame context passed to every script.
///
/// Scripts receive this and call Host API functions on it. The context
/// owns mutable access to the scene, audio queue, and read-only input/time.
pub struct ScriptContext<'a> {
    pub view: &'a mut crate::view::RuntimeViewState,
    pub scene: &'a mut SceneGraph,
    pub input: &'a InputSnapshot,
    pub audio: &'a mut AudioCommandQueue,
    pub events: &'a mut ScriptEventQueue,
    pub time: TimeInfo,
    /// Namespace shared by scripts within one runtime, never across players.
    pub instance_id: u64,
    pub owner: Option<SceneNodeId>,
    /// Source attachment key for per-behavior parameter overrides; global graphs have none.
    pub behavior_source: Option<&'a str>,
    /// Includes tombstones so repeated spawn/destroy cannot grow without bound.
    pub entity_limit: usize,
    pub cancellation: Option<&'a AtomicBool>,
    pub deadline: Option<Instant>,
    /// Shared runtime navigation host. A world owns one handle and every hook
    /// borrows it through the context, so a script can issue several requests
    /// without re-lending a reference per call.
    pub navigation: Option<std::sync::Arc<dyn crate::navigation_api::NavigationHost + Send + Sync>>,
}

impl<'a> ScriptContext<'a> {
    /// Events are delivered at the next safe tick, never by a reentrant call.
    pub fn emit_event(
        &mut self,
        target: Option<NodeHandle>,
        name: &str,
        value: ScriptValue,
    ) -> ScriptResult<()> {
        if self.events.events.len() >= 256 || name.is_empty() || name.len() > 128 {
            return Err(crate::ScriptError::InvalidArgument(
                "event queue budget exceeded or invalid event name".into(),
            ));
        }
        if let Some(target) = target {
            target.resolve(self)?;
        }
        value.validate_event_payload()?;
        self.events.events.push(ScriptEvent {
            name: name.into(),
            target,
            value,
        });
        Ok(())
    }
    /// Schedules a delayed event (the Rhai helper 'after'). Fires on the next
    /// fixed dispatch once runtime elapsed time reaches delay seconds.
    pub fn schedule_after(
        &mut self,
        delay: f64,
        name: &str,
        value: ScriptValue,
    ) -> ScriptResult<()> {
        if self.events.timers.len() >= 256 || name.is_empty() || name.len() > 128 {
            return Err(crate::ScriptError::InvalidArgument(
                "timer queue budget exceeded or invalid event name".into(),
            ));
        }
        if !delay.is_finite() || !(0.0..=3600.0).contains(&delay) {
            return Err(crate::ScriptError::InvalidArgument(
                "timer delay must be finite and between 0 and 3600 seconds".into(),
            ));
        }
        value.validate_event_payload()?;
        self.events.timers.push(ScriptTimer {
            at_seconds: f64::from(self.time.elapsed) + delay,
            name: name.into(),
            value,
        });
        Ok(())
    }
    /// Writes a bounded value into the shared runtime state store.
    pub fn state_set(&mut self, key: &str, value: ScriptValue) -> ScriptResult<()> {
        if key.is_empty() || key.len() > 128 {
            return Err(crate::ScriptError::InvalidArgument(
                "state key must be 1..=128 bytes".into(),
            ));
        }
        value.validate_event_payload()?;
        if !self.events.state.contains_key(key) && self.events.state.len() >= 256 {
            return Err(crate::ScriptError::InvalidArgument(
                "shared state store exceeds 256 keys".into(),
            ));
        }
        self.events.state.insert(key.to_string(), value);
        Ok(())
    }
    /// Reads a value from the shared runtime state store.
    pub fn state_get(&self, key: &str) -> Option<&ScriptValue> {
        self.events.state.get(key)
    }
    /// Returns whether the shared state store contains the key.
    pub fn state_has(&self, key: &str) -> bool {
        self.events.state.contains_key(key)
    }
    /// Removes one shared state key and reports whether it existed.
    pub fn state_remove(&mut self, key: &str) -> bool {
        self.events.state.remove(key).is_some()
    }
    /// Navigation host available to this hook, when the host attached one.
    pub fn navigation(
        &self,
    ) -> ScriptResult<&(dyn crate::navigation_api::NavigationHost + Send + Sync)> {
        match self.navigation.as_ref() {
            Some(host) => Ok(&**host),
            None => Err(ScriptError::InvalidArgument(
                "navigation is unavailable".into(),
            )),
        }
    }

    pub fn check_budget(&self) -> ScriptResult<()> {
        if self
            .cancellation
            .is_some_and(|flag| flag.load(Ordering::Relaxed))
        {
            return Err(crate::ScriptError::Cancelled);
        }
        if self
            .deadline
            .is_some_and(|deadline| Instant::now() >= deadline)
        {
            return Err(crate::ScriptError::Timeout);
        }
        Ok(())
    }
    /// Delta time in seconds (convenience accessor).
    pub fn delta_time(&self) -> f32 {
        self.time.delta_time
    }

    /// Elapsed time in seconds since scene load.
    pub fn elapsed(&self) -> f32 {
        self.time.elapsed
    }

    // -----------------------------------------------------------------------
    // Scene operations (host::scene_ops)
    // -----------------------------------------------------------------------

    /// Resolve an unambiguous global name, UUID or explicit root path.
    pub fn get_node(&self, name: &str) -> Option<NodeHandle> {
        crate::references::entity(self.scene, name).map(|id| NodeHandle::scoped(id, self))
    }

    pub fn self_node(&self) -> Option<NodeHandle> {
        let id = self.owner?;
        self.scene
            .is_valid_node(id)
            .then(|| NodeHandle::scoped(id, self))
    }

    /// Canonical attachment owner; unrelated to the owner's hierarchy parent.
    pub fn owner(&self) -> Option<NodeHandle> {
        self.self_node()
    }

    pub fn find_child(&self, parent: NodeHandle, name: &str) -> ScriptResult<Option<NodeHandle>> {
        let id = parent.resolve(self)?;
        Ok(crate::references::child(self.scene, id, name).map(|id| NodeHandle::scoped(id, self)))
    }

    pub fn get_parent(&self, child: NodeHandle) -> ScriptResult<Option<NodeHandle>> {
        let id = child.resolve(self)?;
        Ok(self
            .scene
            .get(id)
            .and_then(|node| node.parent)
            .filter(|id| self.scene.is_valid_node(*id))
            .map(|id| NodeHandle::scoped(id, self)))
    }

    /// Spawn a new entity with a primitive shape. Returns a handle.
    pub fn spawn_entity(&mut self, name: &str, primitive: &str) -> ScriptResult<NodeHandle> {
        if self.scene.len() >= self.entity_limit || name.is_empty() || name.len() > 256 {
            return Err(crate::ScriptError::InvalidArgument(
                "entity budget exceeded or invalid name".into(),
            ));
        }
        let prim = parse_primitive(primitive)?;
        let id = self.scene.add_root_with_primitive(name, prim);
        Ok(NodeHandle::scoped(id, self))
    }

    /// Destroy an entity by handle.
    pub fn destroy_entity(&mut self, handle: NodeHandle) -> ScriptResult<()> {
        let id = handle.resolve(self)?;
        let removed = self.scene.remove_node(id);
        if removed {
            Ok(())
        } else {
            Err(crate::errors::ScriptError::InvalidHandle(handle.raw()))
        }
    }

    // -----------------------------------------------------------------------
    // Input operations (host::input_ops)
    // -----------------------------------------------------------------------

    /// Check if a key is currently held down.
    pub fn is_key_pressed(&self, key: &str) -> bool {
        self.input.is_key_held(key)
    }

    /// Check if a key was pressed this frame (edge-triggered).
    pub fn was_key_just_pressed(&self, key: &str) -> bool {
        self.input.was_key_pressed(key)
    }

    /// Check if a mouse button is held (0=left, 1=right, 2=middle).
    pub fn is_mouse_pressed(&self, button: i32) -> bool {
        self.input.is_mouse_held(button)
    }

    // -----------------------------------------------------------------------
    // Audio operations (host::audio_ops)
    // -----------------------------------------------------------------------

    /// Play an audio asset by name.
    pub fn play_audio(&mut self, name: &str) {
        if self.audio.commands.len() < 256 {
            self.audio.play(name);
        }
    }

    /// Stop a playing audio asset.
    pub fn stop_audio(&mut self, name: &str) {
        if self.audio.commands.len() < 256 {
            self.audio.stop(name);
        }
    }

    /// Set the volume of an audio source (0.0 to 1.0).
    pub fn set_volume(&mut self, name: &str, volume: f32) {
        if self.audio.commands.len() < 256 {
            self.audio.set_volume(name, volume.clamp(0.0, 1.0));
        }
    }

    /// Stop every runtime voice.
    pub fn stop_all_audio(&mut self) {
        if self.audio.commands.len() < 256 {
            self.audio.stop_all();
        }
    }

    /// Set one project mixer bus. Values are clamped to 0..1.
    pub fn set_audio_bus_volume(&mut self, bus: raf_core::scene::AudioBus, volume: f32) {
        if self.audio.commands.len() < 256 {
            self.audio.set_bus_volume(bus, volume.clamp(0.0, 1.0));
        }
    }

    // -----------------------------------------------------------------------
    // Editable mesh operations (Tab Mode topology)
    // -----------------------------------------------------------------------

    fn mesh_mut(
        &mut self,
        handle: NodeHandle,
    ) -> ScriptResult<&mut raf_core::scene::EditableMeshData> {
        let id = handle.resolve(self)?;
        let node = self
            .scene
            .get_mut(id)
            .ok_or(ScriptError::InvalidHandle(handle.raw()))?;
        node.editable_mesh.as_mut().ok_or_else(|| {
            ScriptError::InvalidArgument(
                "entity has no editable mesh; author it in Tab Mode first".into(),
            )
        })
    }

    pub fn mesh_vertex_count(&self, handle: NodeHandle) -> ScriptResult<i64> {
        let id = handle.resolve(self)?;
        let node = self
            .scene
            .get(id)
            .ok_or(ScriptError::InvalidHandle(handle.raw()))?;
        Ok(node
            .editable_mesh
            .as_ref()
            .map_or(0, |mesh| mesh.vertices.len() as i64))
    }

    pub fn mesh_face_count(&self, handle: NodeHandle) -> ScriptResult<i64> {
        let id = handle.resolve(self)?;
        let node = self
            .scene
            .get(id)
            .ok_or(ScriptError::InvalidHandle(handle.raw()))?;
        Ok(node
            .editable_mesh
            .as_ref()
            .map_or(0, |mesh| mesh.face_count() as i64))
    }

    pub fn mesh_revision(&self, handle: NodeHandle) -> ScriptResult<i64> {
        let id = handle.resolve(self)?;
        let node = self
            .scene
            .get(id)
            .ok_or(ScriptError::InvalidHandle(handle.raw()))?;
        Ok(node
            .editable_mesh
            .as_ref()
            .map_or(0, |mesh| mesh.revision as i64))
    }

    pub fn mesh_vertex(&self, handle: NodeHandle, index: i64) -> ScriptResult<ScriptValue> {
        let id = handle.resolve(self)?;
        let node = self
            .scene
            .get(id)
            .ok_or(ScriptError::InvalidHandle(handle.raw()))?;
        let mesh = node.editable_mesh.as_ref().ok_or_else(|| {
            ScriptError::InvalidArgument(
                "entity has no editable mesh; author it in Tab Mode first".into(),
            )
        })?;
        if index < 0 {
            return Err(ScriptError::InvalidArgument(
                "mesh vertex index must be non-negative".into(),
            ));
        }
        mesh.vertex_position(index as u32)
            .map(|point| ScriptValue::Vec3(point.to_array()))
            .ok_or_else(|| ScriptError::InvalidArgument("mesh vertex index is out of range".into()))
    }

    pub fn mesh_set_vertex(
        &mut self,
        handle: NodeHandle,
        index: i64,
        x: f32,
        y: f32,
        z: f32,
    ) -> ScriptResult<()> {
        if !x.is_finite() || !y.is_finite() || !z.is_finite() || index < 0 {
            return Err(ScriptError::InvalidArgument(
                "mesh vertex requires a finite position and non-negative index".into(),
            ));
        }
        let mesh = self.mesh_mut(handle)?;
        let index = index as u32;
        let current = mesh.vertex_position(index).ok_or_else(|| {
            ScriptError::InvalidArgument("mesh vertex index is out of range".into())
        })?;
        mesh.move_vertices(&[index], [x - current.x, y - current.y, z - current.z])
            .map_err(|error| ScriptError::InvalidArgument(error.into()))?;
        Ok(())
    }

    pub fn mesh_move_vertex(
        &mut self,
        handle: NodeHandle,
        index: i64,
        x: f32,
        y: f32,
        z: f32,
    ) -> ScriptResult<()> {
        if !x.is_finite() || !y.is_finite() || !z.is_finite() || index < 0 {
            return Err(ScriptError::InvalidArgument(
                "mesh vertex requires a finite delta and non-negative index".into(),
            ));
        }
        let mesh = self.mesh_mut(handle)?;
        mesh.move_vertices(&[index as u32], [x, y, z])
            .map_err(|error| ScriptError::InvalidArgument(error.into()))?;
        Ok(())
    }

    pub fn mesh_extrude(
        &mut self,
        handle: NodeHandle,
        face: i64,
        distance: f32,
    ) -> ScriptResult<i64> {
        if face < 0 || !distance.is_finite() {
            return Err(ScriptError::InvalidArgument(
                "mesh extrude requires a non-negative face and finite distance".into(),
            ));
        }
        let mesh = self.mesh_mut(handle)?;
        let outcome = mesh
            .extrude_faces(&[face as u32], distance)
            .map_err(|error| ScriptError::InvalidArgument(error.into()))?;
        Ok(outcome
            .created_faces
            .first()
            .copied()
            .map_or(-1, |face| face as i64))
    }

    pub fn mesh_inset(&mut self, handle: NodeHandle, face: i64, amount: f32) -> ScriptResult<i64> {
        if face < 0 || !amount.is_finite() {
            return Err(ScriptError::InvalidArgument(
                "mesh inset requires a non-negative face and finite amount".into(),
            ));
        }
        let mesh = self.mesh_mut(handle)?;
        let outcome = mesh
            .inset_faces(&[face as u32], amount.clamp(0.0, 0.99))
            .map_err(|error| ScriptError::InvalidArgument(error.into()))?;
        Ok(outcome
            .created_faces
            .first()
            .copied()
            .map_or(-1, |face| face as i64))
    }

    pub fn mesh_subdivide(&mut self, handle: NodeHandle, face: i64) -> ScriptResult<i64> {
        if face < 0 {
            return Err(ScriptError::InvalidArgument(
                "mesh subdivide requires a non-negative face".into(),
            ));
        }
        let mesh = self.mesh_mut(handle)?;
        let outcome = mesh
            .subdivide_faces(&[face as u32])
            .map_err(|error| ScriptError::InvalidArgument(error.into()))?;
        Ok(outcome
            .created_faces
            .first()
            .copied()
            .map_or(-1, |face| face as i64))
    }

    pub fn mesh_delete_face(&mut self, handle: NodeHandle, face: i64) -> ScriptResult<()> {
        if face < 0 {
            return Err(ScriptError::InvalidArgument(
                "mesh delete requires a non-negative face".into(),
            ));
        }
        let mesh = self.mesh_mut(handle)?;
        mesh.delete_faces(&[face as u32])
            .map_err(|error| ScriptError::InvalidArgument(error.into()))?;
        Ok(())
    }

    pub fn mesh_reset(&mut self, handle: NodeHandle) -> ScriptResult<()> {
        let id = handle.resolve(self)?;
        let node = self
            .scene
            .get_mut(id)
            .ok_or(ScriptError::InvalidHandle(handle.raw()))?;
        node.editable_mesh = None;
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Time operations (host::time_ops)
    // -----------------------------------------------------------------------

    /// Get the delta time in seconds for this frame.
    pub fn get_delta_time(&self) -> f32 {
        self.time.delta_time
    }

    /// Get elapsed time in seconds since scene load.
    pub fn get_elapsed_time(&self) -> f32 {
        self.time.elapsed
    }

    // -----------------------------------------------------------------------
    // Script interop (host::interop_ops)
    // -----------------------------------------------------------------------

    /// Call a function defined in another script.
    /// Tier 1 only for now (Rhai calling Rhai). WASM interop in Phase D.
    pub fn call_script_function(
        &mut self,
        _script_path: &str,
        _function: &str,
        _args: Vec<ScriptValue>,
    ) -> ScriptResult<ScriptValue> {
        Err(crate::ScriptError::InvalidArgument(
            "direct inter-script calls are not supported; use emit_event or send_event".into(),
        ))
    }
}

/// Parse a primitive name string into a `Primitive` enum value.
fn parse_primitive(name: &str) -> ScriptResult<raf_core::scene::Primitive> {
    use raf_core::scene::Primitive;
    Ok(match name.to_lowercase().as_str() {
        "cube" | "box" => Primitive::Cube,
        "sphere" | "ball" => Primitive::Sphere,
        "plane" | "ground" => Primitive::Plane,
        "cylinder" | "tube" => Primitive::Cylinder,
        "capsule" => Primitive::Capsule,
        "wedge" | "ramp" => Primitive::Wedge,
        "torus" | "donut" => Primitive::Torus,
        "prism" => Primitive::Prism,
        "sphere2d" | "billboard_sphere" | "sphere_2d" => Primitive::Sphere2D,
        // Sprite2D was retired: 2D game content is an orthographic 3D plane.
        "sprite" | "sprite2d" | "billboard" => Primitive::Plane,
        "empty" | "group" => Primitive::Empty,
        _ => {
            return Err(crate::ScriptError::InvalidArgument(format!(
                "unknown primitive: {name}"
            )))
        }
    })
}
