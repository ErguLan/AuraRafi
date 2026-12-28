// Headless smoke probe: proves the committed input tape reaches Rhai gameplay.
let moved_frames = 0;

fn on_start() {
    let me = owner();
    me.set_property("probe_state", 1);
}

fn on_update(dt) {
    if !is_key_pressed("d") { return; }
    let me = owner();
    me.move_by(0.5, 0.0, 0.0);
    moved_frames += 1;
    me.set_property("moved_frames", moved_frames);
}
