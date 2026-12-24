//! The authored HUD is a normal subtree. Only its live values belong to the player.
//! The starter interaction menu is frameless (no card backdrop) and follows the
//! quiet, right-aligned focus typography of cinematic action games: a tiny focus
//! eyebrow above the action list, a hairline, then the target name.
use crate::game_ui::UiAnchoredRect;
use crate::*;
pub const BODY: &str = "interaction.hud";
pub const DISMISSED: &str = "interaction-hud-removed";
#[derive(serde::Deserialize)]
struct Theme {
    width: f32,
    height: f32,
    margin: [f32; 2],
    /// Dark ink used behind the primary action row.
    background: [u8; 4],
    /// Hairline and glyph outline colour.
    border: [u8; 4],
    /// Focus eyebrow colour.
    accent: [u8; 4],
    ink: [u8; 4],
    secondary: [u8; 4],
}
fn text_label(id: &str, key: &str, style: UiTextStyle) -> UiNode {
    UiNode::new(id, UiNodeKind::Label)
        .with_text_key(key)
        .with_text_style(style)
        .with_text_overflow(UiTextOverflow::Ellipsis)
        .with_layout(UiLayout::fit_content())
}
fn key_glyph(id: &str, key: &str, theme: &Theme) -> UiNode {
    UiNode::new(id, UiNodeKind::Label)
        .with_text_key(key)
        .with_text_style(UiTextStyle::button(theme.ink).with_size(10.5))
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            justify_content: UiJustify::Center,
            padding: UiSpacing::xy(6., 0.),
            height_mode: UiSizeMode::Fixed,
            basis: [0.0, 20.0],
            ..UiLayout::fit_content()
        })
        .with_style(UiStyle {
            fill: [0, 0, 0, 0],
            border: theme.border,
            border_width: 1.,
            radius: 10.,
            text: theme.ink,
            opacity: 1.,
        })
}
/// Marks a node as hidden until the runtime binds a value to it.
fn hidden(mut node: UiNode) -> UiNode {
    node.hidden = true;
    node
}
fn action_row(index: usize, label_key: &str, glyph_key: &str, theme: &Theme) -> UiNode {
    let id = format!("interaction.action.{index}");
    let selected = index == 0;
    UiNode::row(
        id.clone(),
        [
            text_label(
                &format!("{id}.label"),
                label_key,
                UiTextStyle::button(theme.ink).with_size(12.5),
            ),
            key_glyph(&format!("{id}.key"), glyph_key, theme),
            // A duplicated action key is disambiguated with a second glyph.
            hidden(text_label(
                &format!("{id}.plus"),
                "starter.key_separator",
                UiTextStyle::button(theme.secondary).with_size(10.5),
            )),
            hidden(key_glyph(
                &format!("{id}.extra"),
                "starter.key3_preview",
                theme,
            )),
        ],
    )
    .with_layout(UiLayout {
        flow: UiFlow::Row,
        align_items: UiAlign::Center,
        justify_content: UiJustify::End,
        gap: 10.,
        padding: UiSpacing::xy(8., 2.),
        width_mode: UiSizeMode::Fixed,
        height_mode: UiSizeMode::FitContent,
        basis: [theme.width - 4., 0.],
        ..UiLayout::fit_content()
    })
    .with_event(UiEventBinding::command(UiEventKind::Click, "interaction.primary"))
    .with_style(UiStyle {
        fill: if selected {
            theme.background
        } else {
            [0, 0, 0, 0]
        },
        radius: 3.,
        ..UiStyle::transparent()
    })
}
pub fn preset() -> UiNode {
    let t: Theme =
        serde_json::from_str(include_str!("../../../assets/foundations/interaction.json"))
            .expect("bundled interaction theme");
    let focus_strip = UiNode::new("interaction.focus", UiNodeKind::Panel)
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            align_items: UiAlign::End,
            justify_content: UiJustify::End,
            gap: 1.0,
            padding: UiSpacing::xy(4., 0.),
            width_mode: UiSizeMode::Fixed,
            height_mode: UiSizeMode::FitContent,
            basis: [t.width - 4., 0.],
            ..UiLayout::fit_content()
        })
        .with_child(text_label(
            "interaction.focus.label",
            "starter.focus_label",
            UiTextStyle::label(t.accent).with_size(9.),
        ))
        .with_child(text_label(
            "interaction.hint",
            "starter.focus_hint",
            UiTextStyle::label(t.secondary).with_size(10.5),
        ));
    let divider = UiNode::new("interaction.divider", UiNodeKind::Separator)
        .with_layout(UiLayout::fixed(204., 1.))
        .with_style(UiStyle {
            fill: [t.border[0], t.border[1], t.border[2], 76],
            ..UiStyle::transparent()
        });
    let target = UiNode::row(
        "interaction.target",
        [text_label(
            "interaction.target.name",
            "starter.target_preview",
            UiTextStyle::panel_title(t.ink).with_size(14.),
        )],
    )
    .with_layout(UiLayout {
        flow: UiFlow::Row,
        align_items: UiAlign::Center,
        justify_content: UiJustify::End,
        gap: 8.,
        padding: UiSpacing::xy(4., 0.),
        width_mode: UiSizeMode::Fixed,
        height_mode: UiSizeMode::FitContent,
        basis: [t.width - 4., 0.],
        ..UiLayout::fit_content()
    })
    .with_event(UiEventBinding::command(UiEventKind::Click, "interaction.primary"));
    // The body is a passive frame. Only the visible rows take the pointer,
    // so the invisible frame never steals input from the world.
    UiNode::new(BODY, UiNodeKind::Button)
        .with_class(crate::overlap::REPORT_OVERLAP)
        .with_accessibility_label_key("starter.proximity")
        .with_layout(UiLayout {
            anchored: Some(UiAnchoredRect {
                anchor: [1., 1.],
                pivot: [1., 1.],
                relative_size: [0.; 2],
                offset: [-t.margin[0], -t.margin[1]],
                size: [t.width, t.height],
            }),
            flow: UiFlow::Column,
            align_items: UiAlign::End,
            justify_content: UiJustify::End,
            gap: 3.,
            padding: UiSpacing::xy(2., 2.),
            ..UiLayout::fixed(t.width, t.height)
        })
        .with_style(UiStyle::transparent())
        .with_child(focus_strip)
        .with_child(action_row(
            0,
            "starter.action1_preview",
            "starter.key_preview",
            &t,
        ))
        .with_child(action_row(
            1,
            "starter.action2_preview",
            "starter.key2_preview",
            &t,
        ))
        .with_child(action_row(
            2,
            "starter.action3_preview",
            "starter.key3_preview",
            &t,
        ))
        .with_child(divider)
        .with_child(target)
}
pub fn suppressed(doc: &UiDocument) -> bool {
    doc.root.classes.iter().any(|v| v == DISMISSED)
}
pub fn take(doc: &mut UiDocument) -> Option<UiNode> {
    if suppressed(doc) {
        return None;
    }
    let card = doc.detach_node(BODY).unwrap_or_else(preset);
    // Older projects saved the framed card body without the focus/action/target
    // slots; upgrade that body to the current frameless focus HUD.
    let card = if card.find("interaction.target").is_some() {
        card
    } else {
        preset()
    };
    doc.bindings
        .retain(|binding| card.find(&binding.node).is_none());
    Some(card)
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::authoring::{apply_ui_edits, UiEdit};
    #[test]
    fn starter_hud_protection_and_override() {
        let mut doc = UiDocument::blank("HUD");
        doc.root.children.push(preset());
        doc.validate().unwrap();
        assert!(apply_ui_edits(&mut doc, &[UiEdit::Remove { node: BODY.into() }]).is_err());
        doc.find_node_mut(BODY).unwrap().style.radius = 3.;
        assert_eq!(take(&mut doc.clone()).unwrap().style.radius, 3.);
        apply_ui_edits(&mut doc, &[UiEdit::ForceRemove { node: BODY.into() }]).unwrap();
        assert!(take(&mut doc).is_none());
    }
    #[test]
    fn starter_hud_is_frameless_and_lists_actions_above_the_target() {
        let hud = preset();
        assert_eq!(hud.style.fill, [0; 4]);
        assert_eq!(hud.style.border_width, 0.0);
        for id in [
            "interaction.focus.label",
            "interaction.hint",
            "interaction.action.0.label",
            "interaction.action.0.key",
            "interaction.action.2.key",
            "interaction.divider",
            "interaction.target.name",
        ] {
            assert!(hud.find(id).is_some(), "missing {id}");
        }
        let index = |id: &str| hud.children.iter().position(|c| c.id == id).unwrap();
        assert!(index("interaction.focus") < index("interaction.action.0"));
        assert!(index("interaction.action.2") < index("interaction.divider"));
        assert!(index("interaction.divider") < index("interaction.target"));
    }
}
