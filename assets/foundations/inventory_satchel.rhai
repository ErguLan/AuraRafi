// Original satchel HUD for the optional Quick Start inventory.
// Press I to open the field satchel. The strip stays visible as a quiet
// loadout rail; the open panel lists the authored starter contents.

let satchel_open = false;
let satchel_ready = false;
let satchel_was_down = false;

fn satchel_label(id, text) {
    ui_text(ui_element("main", id), text);
}

fn satchel_ensure() {
    if satchel_ready {
        return;
    }
    ui_create("main", "root", "satchel_rail", "panel");
    ui_create("main", "satchel_rail", "satchel_hint", "label");
    ui_create("main", "root", "satchel_panel", "panel");
    ui_create("main", "satchel_panel", "satchel_title", "label");
    ui_create("main", "satchel_panel", "satchel_weight", "label");
    ui_create("main", "satchel_panel", "satchel_slot_0", "label");
    ui_create("main", "satchel_panel", "satchel_slot_1", "label");
    ui_create("main", "satchel_panel", "satchel_slot_2", "label");
    ui_create("main", "satchel_panel", "satchel_slot_3", "label");
    satchel_ready = true;
}

fn satchel_refresh() {
    let kits = inv_count("Stick", "field_kit");
    let water = inv_count("Stick", "canteen");
    satchel_label("satchel_hint", "I  satchel");
    satchel_label("satchel_title", "Field satchel");
    satchel_label("satchel_weight", "Load  " + (kits + water));
    satchel_label("satchel_slot_0", "01  field kit  x" + kits);
    satchel_label("satchel_slot_1", "02  canteen  x" + water);
    satchel_label("satchel_slot_2", "03  empty");
    satchel_label("satchel_slot_3", "04  empty");
    ui_visible(ui_element("main", "satchel_panel"), satchel_open);
}

fn on_start() {
    satchel_ensure();
    satchel_refresh();
}

fn on_update(dt) {
    satchel_ensure();
    let down = is_key_pressed("i");
    if down && !satchel_was_down {
        satchel_open = !satchel_open;
    }
    satchel_was_down = down;
    satchel_refresh();
}
