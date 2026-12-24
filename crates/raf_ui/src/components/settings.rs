//! Compact, theme-aware settings. A row has one action and one focus target.
use super::UiComponents;
use crate::*;
impl UiComponents {
    fn setting(&self, id: &str, label: &str, width: f32, height: f32, action: UiAction) -> UiNode {
        UiNode::new(id, UiNodeKind::Button)
            .focusable()
            .with_class("raf-setting")
            .with_event(UiEventBinding {
                event: UiEventKind::Click,
                action,
            })
            .with_accessibility_label_key(label)
            .with_tooltip_key(label)
            .with_layout(UiLayout {
                flow: UiFlow::Row,
                align_items: UiAlign::Center,
                justify_content: UiJustify::SpaceBetween,
                padding: UiSpacing::xy(10., 0.),
                ..UiLayout::fixed(width.max(1.), height)
            })
            .with_style(UiStyle {
                fill: self.tokens.surface_alt,
                radius: 8.,
                ..UiStyle::transparent()
            })
    }
    fn caption(&self, id: String, label: &str, width: f32, style: UiTextStyle) -> UiNode {
        UiNode::new(id, UiNodeKind::Label)
            .with_text_key(label)
            .with_text_style(style)
            .with_text_overflow(UiTextOverflow::Ellipsis)
            .with_layout(UiLayout::fixed(width.max(1.), 18.))
    }
    pub fn switch_row(
        &self,
        id: &str,
        label: &str,
        hint: Option<&str>,
        checked: bool,
        width: f32,
        action: UiAction,
    ) -> UiNode {
        let t = self.tokens;
        let w = (width - 64.).max(1.);
        let mut text = UiNode::new(format!("{id}.text"), UiNodeKind::Panel)
            .with_layout(UiLayout {
                flow: UiFlow::Column,
                ..UiLayout::fixed(w, if hint.is_some() { 36. } else { 18. })
            })
            .with_child(self.caption(format!("{id}.name"), label, w, UiTextStyle::button(t.text)));
        if let Some(key) = hint {
            text = text.with_child(self.caption(
                format!("{id}.hint"),
                key,
                w,
                UiTextStyle::label(t.text_muted),
            ));
        }
        let track = UiNode::new(format!("{id}.track"), UiNodeKind::Panel)
            .with_layout(UiLayout {
                flow: UiFlow::Row,
                align_items: UiAlign::Center,
                justify_content: if checked {
                    UiJustify::End
                } else {
                    UiJustify::Start
                },
                padding: UiSpacing::same(3.),
                ..UiLayout::fixed(34., 20.)
            })
            .with_style(UiStyle {
                fill: if checked { t.accent } else { t.border },
                radius: 10.,
                ..UiStyle::transparent()
            })
            .with_child(
                UiNode::new(format!("{id}.knob"), UiNodeKind::Panel)
                    .with_layout(UiLayout::fixed(14., 14.))
                    .with_style(UiStyle {
                        fill: if checked {
                            t.chrome().icon_on_accent
                        } else {
                            t.text
                        },
                        radius: 7.,
                        ..UiStyle::transparent()
                    }),
            );
        let row = self
            .setting(
                id,
                label,
                width,
                if hint.is_some() { 50. } else { 34. },
                action,
            )
            .with_accessibility_role(UiAccessibilityRole::Checkbox)
            .with_accessibility_checked(checked)
            .with_child(text)
            .with_child(track);
        if let Some(hint) = hint {
            row.with_accessibility_description_key(hint)
                .with_tooltip_key(hint)
        } else {
            row
        }
    }
    pub fn choice_row(
        &self,
        id: &str,
        label: &str,
        value: &str,
        width: f32,
        action: UiAction,
    ) -> UiNode {
        let w = (width - 46.).max(1.);
        self.setting(id, label, width, 32., action)
            .with_tooltip_key(value)
            .with_accessibility_description_key(value)
            .with_child(self.caption(
                format!("{id}.field"),
                label,
                w * 0.4,
                UiTextStyle::label(self.tokens.text_muted),
            ))
            .with_child(self.caption(
                format!("{id}.value"),
                value,
                w * 0.6,
                UiTextStyle::button(self.tokens.accent),
            ))
            .with_child(
                UiNode::new(format!("{id}.arrow"), UiNodeKind::Label)
                    .with_layout(UiLayout::fixed(16., 16.))
                    .with_icon(
                        UiIcon::new(UiIconId::ChevronRight)
                            .with_size(UiIconSize::Small)
                            .with_tint(self.tokens.text_muted),
                    ),
            )
    }
}
