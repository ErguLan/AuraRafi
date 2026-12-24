//! Runtime presentation only; execution state is owned by raf_runtime.
use crate::runtime_log::{RuntimeConsolePresentation, RuntimeLogEntry, RuntimeLogFilter};
use raf_core::{config::Language, i18n::t};
use raf_render::api_graphic_basic::ui_surface::{StudioUiPalette, UiSurface};
use raf_runtime::RuntimePhase;
use raf_ui::{
    UiAccessibilityRole, UiAlign, UiEventBinding, UiEventKind, UiFlow, UiFontWeight, UiIcon,
    UiIconId, UiIconSize, UiJustify, UiLayout, UiNode, UiNodeKind, UiRect, UiSizeMode, UiSpacing,
    UiStyle, UiTextOverflow, UiTextRole, UiTextStyle,
};

/// Height reserved by the full runtime shell.
pub const RUNTIME_SHELL_HEIGHT: f32 = 40.0;
const SHELL_HEIGHT: f32 = RUNTIME_SHELL_HEIGHT;
const COMPACT_PILL_HEIGHT: f32 = 36.0;
const CONSOLE_STRIP_HEIGHT: f32 = 30.0;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RuntimeToolbarState {
    pub phase: Option<RuntimePhase>,
    pub can_launch: bool,
    pub instances: usize,
}

/// Complete presentation state for the separate runtime window.
pub struct RuntimeShellView<'a> {
    pub project_name: &'a str,
    pub phase: Option<RuntimePhase>,
    pub can_launch: bool,
    pub instances: usize,
    pub fps: u32,
    pub frame_ms: f32,
    pub elapsed_secs: f64,
    pub fixed_hz: u32,
    pub entities: u32,
    pub scripts: u32,
    pub camera_mode: &'a str,
    pub compact: bool,
    pub console: RuntimeConsolePresentation,
    pub filter: RuntimeLogFilter,
    pub entries: &'a [RuntimeLogEntry],
    pub error_count: usize,
    pub warning_count: usize,
    pub total_entries: usize,
    pub script_count: usize,
    pub menu_open: bool,
    pub missing_camera: bool,
    pub diagnostics: bool,
    pub debug_text: Option<&'a str>,
    pub language: Language,
}

struct Transport {
    icon: UiIconId,
    command: &'static str,
    key: &'static str,
    enabled: bool,
    accent: bool,
}

fn primary_transport(state: &RuntimeToolbarState) -> Transport {
    match state.phase {
        Some(RuntimePhase::Preparing) => Transport {
            icon: UiIconId::Stop,
            command: "runtime.stop",
            key: "runtime.cancel",
            enabled: true,
            accent: false,
        },
        Some(RuntimePhase::Running) => Transport {
            icon: UiIconId::Pause,
            command: "runtime.pause",
            key: "runtime.pause",
            enabled: true,
            accent: false,
        },
        Some(RuntimePhase::Paused) => Transport {
            icon: UiIconId::Play,
            command: "runtime.resume",
            key: "runtime.resume",
            enabled: true,
            accent: true,
        },
        Some(RuntimePhase::Stopping) => Transport {
            icon: UiIconId::Stop,
            command: "runtime.stop",
            key: "runtime.stopping",
            enabled: false,
            accent: false,
        },
        Some(RuntimePhase::Failed) => Transport {
            icon: UiIconId::Refresh,
            command: "runtime.reload",
            key: "runtime.retry",
            enabled: true,
            accent: true,
        },
        Some(RuntimePhase::Stopped) | None => Transport {
            icon: UiIconId::Play,
            command: "runtime.play",
            key: "runtime.play",
            enabled: state.can_launch,
            accent: true,
        },
    }
}

fn phase_color(tokens: raf_ui::UiTokens, phase: Option<RuntimePhase>) -> [u8; 4] {
    match phase {
        Some(RuntimePhase::Running) => tokens.positive,
        Some(RuntimePhase::Paused) => tokens.warning,
        Some(RuntimePhase::Preparing) => tokens.info,
        Some(RuntimePhase::Stopping) => tokens.warning,
        Some(RuntimePhase::Failed) => tokens.danger,
        Some(RuntimePhase::Stopped) | None => tokens.text_muted,
    }
}

fn mono_style(color: [u8; 4]) -> UiTextStyle {
    UiTextStyle {
        role: UiTextRole::Monospace,
        size_px: 11.5,
        line_height_px: 16.0,
        weight: UiFontWeight::Regular,
        color,
        inherit_color: false,
    }
}

fn caption_style(color: [u8; 4]) -> UiTextStyle {
    UiTextStyle {
        role: UiTextRole::Label,
        size_px: 11.5,
        line_height_px: 16.0,
        weight: UiFontWeight::Medium,
        color,
        inherit_color: false,
    }
}

fn dot(id: &str, color: [u8; 4], size: f32) -> UiNode {
    UiNode::new(id, UiNodeKind::Panel)
        .with_layout(UiLayout::fixed(size, size))
        .with_style(UiStyle {
            fill: color,
            radius: size * 0.5,
            ..UiStyle::transparent()
        })
}

fn with_alpha(color: [u8; 4], alpha: u8) -> [u8; 4] {
    [color[0], color[1], color[2], alpha]
}

fn separator(id: &str, color: [u8; 4], width: f32, height: f32) -> UiNode {
    UiNode::new(id, UiNodeKind::Panel)
        .with_layout(UiLayout::fixed(width, height))
        .with_style(UiStyle {
            fill: color,
            ..UiStyle::transparent()
        })
}

fn icon_panel(id: &str, icon: UiIconId, tint: [u8; 4], size: f32) -> UiNode {
    UiNode::new(id, UiNodeKind::Panel)
        .with_layout(UiLayout::fixed(size, size))
        .with_icon(
            UiIcon::new(icon)
                .with_size(UiIconSize::Small)
                .with_tint(tint),
        )
}

fn icon_button(
    id: &str,
    icon: UiIconId,
    command: &str,
    key: &str,
    size: f32,
    tint: [u8; 4],
    class: &str,
) -> UiNode {
    UiNode::new(id, UiNodeKind::Button)
        .with_class(class)
        .with_layout(UiLayout::fixed(size, size))
        .with_tooltip_key(key)
        .with_accessibility_label_key(key)
        .with_accessibility_role(UiAccessibilityRole::Button)
        .focusable()
        .with_child(icon_panel(
            &format!("{id}.icon"),
            icon,
            tint,
            (size - 8.0).max(12.0),
        ))
        .with_event(UiEventBinding::command(UiEventKind::Click, command))
}

fn text_label(id: impl Into<String>, value: impl Into<String>, style: UiTextStyle) -> UiNode {
    UiNode::new(id, UiNodeKind::Label)
        .with_text_value(value)
        .with_text_overflow(UiTextOverflow::Ellipsis)
        .with_text_style(style)
        .with_layout(UiLayout::fit_content())
}

fn primary_button(palette: StudioUiPalette, state: &RuntimeToolbarState, size: f32) -> UiNode {
    let tokens = palette.tokens();
    let transport = primary_transport(state);
    let fill = if transport.accent {
        tokens.accent
    } else {
        tokens.surface_raised
    };
    let tint = if transport.accent {
        tokens.background
    } else {
        tokens.text
    };
    let mut button = UiNode::new("runtime.control.primary", UiNodeKind::Button)
        .with_class(if transport.accent {
            "runtime-primary runtime-primary-accent"
        } else {
            "runtime-primary"
        })
        .with_layout(UiLayout::fixed(size, size))
        .with_style(UiStyle {
            fill,
            radius: 6.0,
            ..UiStyle::transparent()
        })
        .with_tooltip_key(transport.key)
        .with_accessibility_label_key(transport.key)
        .with_accessibility_role(UiAccessibilityRole::Button)
        .focusable()
        .disabled(!transport.enabled)
        .with_child(icon_panel(
            "runtime.control.primary.icon",
            transport.icon,
            tint,
            (size - 8.0).max(12.0),
        ))
        .with_event(UiEventBinding::command(
            UiEventKind::Click,
            transport.command,
        ));
    if !transport.enabled {
        button = button.with_class("runtime-disabled");
    }
    button
}

/// Transport used by the editor application bar and the runtime shell.
///
/// There is one primary control in one position. Running shows Pause, Paused
/// shows Resume with a Play icon, and Preparing exposes Cancel in the same slot.
pub fn runtime_controls(palette: StudioUiPalette, state: &RuntimeToolbarState) -> UiNode {
    let tokens = palette.tokens();
    let paused = state.phase == Some(RuntimePhase::Paused);
    let active = matches!(
        state.phase,
        Some(
            RuntimePhase::Preparing
                | RuntimePhase::Running
                | RuntimePhase::Paused
                | RuntimePhase::Stopping
                | RuntimePhase::Failed
        )
    );
    let mut root = UiNode::new("runtime.controls", UiNodeKind::Toolbar)
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            gap: 2.0,
            align_items: UiAlign::Center,
            padding: UiSpacing::xy(4.0, 1.0),
            ..UiLayout::fixed(0.0, 28.0).with_width_mode(UiSizeMode::FitContent)
        })
        .with_style(UiStyle {
            fill: tokens.surface_raised,
            radius: 6.0,
            ..UiStyle::transparent()
        })
        .with_child(primary_button(palette, state, 26.0))
        .with_child(
            icon_button(
                "runtime.control.step",
                UiIconId::StepForward,
                "runtime.step",
                "runtime.step",
                26.0,
                if paused {
                    tokens.text
                } else {
                    tokens.text_muted
                },
                "runtime-transport",
            )
            .disabled(!paused),
        )
        .with_child(
            icon_button(
                "runtime.control.stop",
                UiIconId::Stop,
                "runtime.stop",
                "runtime.stop",
                26.0,
                tokens.text,
                "runtime-transport",
            )
            .disabled(!active || state.phase == Some(RuntimePhase::Preparing))
            .with_hidden(!active || state.phase == Some(RuntimePhase::Preparing)),
        );
    root = root.with_child(separator(
        "runtime.control.separator",
        tokens.border,
        1.0,
        16.0,
    ));
    if state.instances > 0 {
        root = root.with_child(
            UiNode::new("runtime.control.phase", UiNodeKind::Label)
                .with_text_key(phase_key(state.phase))
                .with_layout(UiLayout {
                    padding: UiSpacing::xy(6.0, 0.0),
                    ..UiLayout::fit_content()
                })
                .with_text_style(UiTextStyle::label(tokens.text_muted)),
        );
    }
    if state.instances > 1 {
        root = root.with_child(
            UiNode::new("runtime.control.instance", UiNodeKind::Button)
                .with_text_value(state.instances.to_string())
                .with_tooltip_key("runtime.next")
                .with_accessibility_label_key("runtime.next")
                .focusable()
                .with_layout(UiLayout::fixed(32.0, 26.0))
                .with_event(UiEventBinding::command(UiEventKind::Click, "runtime.next")),
        );
    }
    root
}

fn shell_drag_region(
    palette: StudioUiPalette,
    view: &RuntimeShellView<'_>,
    show_phase: bool,
) -> UiNode {
    let tokens = palette.tokens();
    let mut drag = UiNode::new("runtime.shell.drag", UiNodeKind::Panel)
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            gap: 7.0,
            grow: 1.0,
            overflow: raf_ui::UiOverflow::Clip,
            ..UiLayout::fill(UiFlow::Row)
        })
        .with_event(UiEventBinding::command(
            UiEventKind::DragStart,
            "window.drag",
        ))
        .with_event(UiEventBinding::command(
            UiEventKind::DoubleClick,
            "window.maximize",
        ))
        .with_child(
            UiNode::new("runtime.shell.project-mark", UiNodeKind::Panel)
                .with_layout(UiLayout::fixed(24.0, 24.0))
                .with_style(UiStyle {
                    fill: tokens.surface_raised,
                    radius: 5.0,
                    ..UiStyle::transparent()
                })
                .with_icon(
                    UiIcon::new(UiIconId::Scene)
                        .with_size(UiIconSize::Small)
                        .with_tint(tokens.accent),
                ),
        )
        .with_child(
            UiNode::new("runtime.shell.project", UiNodeKind::Label)
                .with_text_value(view.project_name)
                .with_tooltip_value(view.project_name)
                .with_text_overflow(UiTextOverflow::Ellipsis)
                .with_text_style(UiTextStyle::button(tokens.text))
                .with_layout(UiLayout {
                    grow: 1.0,
                    ..UiLayout::fixed(0.0, 24.0).with_width_mode(UiSizeMode::Fill)
                })
                .with_event(UiEventBinding::command(
                    UiEventKind::DragStart,
                    "window.drag",
                ))
                .with_event(UiEventBinding::command(
                    UiEventKind::DoubleClick,
                    "window.maximize",
                )),
        );
    if show_phase {
        drag = drag
            .with_child(dot(
                "runtime.shell.state-dot",
                phase_color(tokens, view.phase),
                8.0,
            ))
            .with_child(
                UiNode::new("runtime.shell.phase", UiNodeKind::Label)
                    .with_text_key(phase_key(view.phase))
                    .with_text_style(caption_style(tokens.text_muted))
                    .with_layout(UiLayout::fit_content()),
            );
    }
    drag = drag.with_child(
        UiNode::new("runtime.shell.camera", UiNodeKind::Label)
            .with_text_value(view.camera_mode.to_string())
            .with_tooltip_key("runtime.camera_mode")
            .with_text_style(caption_style(tokens.text_muted))
            .with_layout(UiLayout {
                padding: UiSpacing::xy(6.0, 2.0),
                ..UiLayout::fit_content()
            })
            .with_style(UiStyle {
                fill: tokens.surface_alt,
                radius: 4.0,
                ..UiStyle::transparent()
            }),
    );
    drag
}

fn metrics_group(palette: StudioUiPalette, view: &RuntimeShellView<'_>, width: f32) -> UiNode {
    let tokens = palette.tokens();
    let show_counts = width >= 1180.0;
    let minutes = (view.elapsed_secs.max(0.0) as u64) / 60;
    let seconds = (view.elapsed_secs.max(0.0) as u64) % 60;
    let mut metrics = UiNode::new("runtime.shell.metrics", UiNodeKind::Toolbar)
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            gap: 7.0,
            padding: UiSpacing::xy(8.0, 0.0),
            ..UiLayout::fixed(0.0, 24.0).with_width_mode(UiSizeMode::FitContent)
        })
        .with_style(UiStyle {
            fill: tokens.surface_alt,
            radius: 5.0,
            ..UiStyle::transparent()
        })
        .with_child(text_label(
            "runtime.shell.fps",
            format!("{} FPS", view.fps),
            mono_style(tokens.text),
        ))
        .with_child(separator(
            "runtime.shell.metrics.separator.0",
            tokens.border,
            1.0,
            12.0,
        ))
        .with_child(text_label(
            "runtime.shell.frame-ms",
            format!("{:.1} ms", view.frame_ms),
            mono_style(tokens.text_muted),
        ))
        .with_child(separator(
            "runtime.shell.metrics.separator.1",
            tokens.border,
            1.0,
            12.0,
        ))
        .with_child(text_label(
            "runtime.shell.elapsed",
            format!("{minutes:02}:{seconds:02}"),
            mono_style(tokens.text_muted),
        ));
    if show_counts {
        metrics = metrics
            .with_child(separator(
                "runtime.shell.metrics.separator.2",
                tokens.border,
                1.0,
                12.0,
            ))
            .with_child(text_label(
                "runtime.shell.fixed-hz",
                format!("{} Hz", view.fixed_hz),
                mono_style(tokens.text_muted),
            ))
            .with_child(text_label(
                "runtime.shell.entities",
                format!(
                    "{} {}",
                    view.entities,
                    t("runtime.entities_short", view.language)
                ),
                mono_style(tokens.text_muted),
            ))
            .with_child(text_label(
                "runtime.shell.scripts",
                format!(
                    "{} {}",
                    view.scripts,
                    t("runtime.scripts_short", view.language)
                ),
                mono_style(tokens.text_muted),
            ));
    }
    metrics
}

fn console_button(palette: StudioUiPalette, view: &RuntimeShellView<'_>, size: f32) -> UiNode {
    let tokens = palette.tokens();
    let active = view.console != RuntimeConsolePresentation::Closed;
    let mut button = UiNode::new("runtime.shell.console", UiNodeKind::Button)
        .with_class(if active {
            "runtime-console-button runtime-console-button-active"
        } else {
            "runtime-console-button"
        })
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            justify_content: UiJustify::Center,
            gap: 3.0,
            padding: UiSpacing::xy(4.0, 0.0),
            width_mode: UiSizeMode::FitContent,
            height_mode: UiSizeMode::Fixed,
            basis: [0.0, size],
            min_size: [size.max(30.0), size],
            ..UiLayout::default()
        })
        .with_tooltip_key("runtime.console.toggle")
        .with_accessibility_label_key("runtime.console.toggle")
        .with_accessibility_role(UiAccessibilityRole::Button)
        .focusable()
        .with_event(UiEventBinding::command(
            UiEventKind::Click,
            "runtime.console.toggle",
        ))
        .with_child(icon_panel(
            "runtime.shell.console.icon",
            UiIconId::Console,
            if view.error_count > 0 {
                tokens.danger
            } else if view.warning_count > 0 {
                tokens.warning
            } else if active {
                tokens.accent
            } else {
                tokens.text_muted
            },
            16.0,
        ));
    let (count, count_color) = if view.error_count > 0 {
        (view.error_count, tokens.danger)
    } else if view.warning_count > 0 {
        (view.warning_count, tokens.warning)
    } else {
        (view.total_entries, tokens.text_muted)
    };
    if count > 0 {
        button = button.with_child(text_label(
            "runtime.shell.console.count",
            count.to_string(),
            mono_style(count_color),
        ));
    }
    button
}

fn window_controls(palette: StudioUiPalette) -> UiNode {
    let tokens = palette.tokens();
    let mut row = UiNode::new("runtime.shell.window", UiNodeKind::Toolbar).with_layout(UiLayout {
        flow: UiFlow::Row,
        align_items: UiAlign::Center,
        gap: 0.0,
        ..UiLayout::fit_content()
    });
    for (id, glyph, command, key, class, color) in [
        (
            "minimize",
            "–",
            "window.minimize",
            "runtime.window.minimize",
            "runtime-window-button",
            tokens.text,
        ),
        (
            "maximize",
            "□",
            "window.maximize",
            "runtime.window.maximize",
            "runtime-window-button",
            tokens.text,
        ),
        (
            "close",
            "×",
            "window.close",
            "runtime.window.close",
            "runtime-window-button runtime-window-close",
            tokens.text,
        ),
    ] {
        row = row.with_child(
            UiNode::new(format!("runtime.shell.window.{id}"), UiNodeKind::Button)
                .with_class(class)
                .with_layout(UiLayout::fixed(30.0, 30.0))
                .with_tooltip_key(key)
                .with_accessibility_label_key(key)
                .with_accessibility_role(UiAccessibilityRole::Button)
                .focusable()
                .with_child(
                    UiNode::new(
                        format!("runtime.shell.window.{id}.content"),
                        UiNodeKind::Panel,
                    )
                    .with_layout(UiLayout {
                        flow: UiFlow::Row,
                        justify_content: UiJustify::Center,
                        align_items: UiAlign::Center,
                        ..UiLayout::fill(UiFlow::Row)
                    })
                    .with_child(
                        UiNode::new(
                            format!("runtime.shell.window.{id}.glyph"),
                            UiNodeKind::Label,
                        )
                        .with_text_value(glyph)
                        .with_text_style(UiTextStyle::button(color))
                        .with_layout(UiLayout::fit_content()),
                    ),
                )
                .with_event(UiEventBinding::command(UiEventKind::Click, command)),
        );
    }
    row
}

fn full_shell(palette: StudioUiPalette, view: &RuntimeShellView<'_>, width: f32) -> UiNode {
    let tokens = palette.tokens();
    let show_phase = width >= 760.0;
    let show_metrics = width >= 900.0;
    let mut shell = UiNode::new("runtime.shell", UiNodeKind::Toolbar)
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            gap: 6.0,
            align_items: UiAlign::Center,
            padding: UiSpacing::xy(8.0, 0.0),
            ..UiLayout::absolute(UiRect::new(0.0, 0.0, width, SHELL_HEIGHT))
        })
        .with_style(UiStyle {
            fill: with_alpha(tokens.surface_alt, 236),
            border: tokens.border,
            text: tokens.text,
            border_width: 0.0,
            radius: 0.0,
            opacity: 1.0,
        })
        .with_child({
            let mut blocker = UiNode::new("runtime.shell.input-blocker", UiNodeKind::Panel)
                .with_layout(UiLayout::absolute(UiRect::new(
                    0.0,
                    0.0,
                    width,
                    SHELL_HEIGHT,
                )))
                .with_style(UiStyle::transparent());
            blocker.interactive = true;
            blocker
        })
        .with_child(shell_drag_region(palette, view, show_phase))
        .with_child({
            let transport = UiNode::new("runtime.shell.transport", UiNodeKind::Toolbar)
                .with_layout(UiLayout {
                    flow: UiFlow::Row,
                    align_items: UiAlign::Center,
                    gap: 2.0,
                    ..UiLayout::fit_content()
                })
                .with_child(primary_button(
                    palette,
                    &RuntimeToolbarState {
                        phase: view.phase,
                        can_launch: view.can_launch,
                        instances: view.instances,
                    },
                    30.0,
                ))
                .with_child(
                    icon_button(
                        "runtime.shell.step",
                        UiIconId::StepForward,
                        "runtime.step",
                        "runtime.step",
                        26.0,
                        if view.phase == Some(RuntimePhase::Paused) {
                            tokens.text
                        } else {
                            tokens.text_muted
                        },
                        "runtime-shell-button",
                    )
                    .disabled(view.phase != Some(RuntimePhase::Paused)),
                )
                .with_child(
                    icon_button(
                        "runtime.shell.stop",
                        UiIconId::Stop,
                        "runtime.stop",
                        "runtime.stop",
                        26.0,
                        tokens.text,
                        "runtime-shell-button",
                    )
                    .disabled(!matches!(
                        view.phase,
                        Some(RuntimePhase::Running | RuntimePhase::Paused | RuntimePhase::Failed)
                    ))
                    .with_hidden(matches!(
                        view.phase,
                        Some(
                            RuntimePhase::Preparing
                                | RuntimePhase::Stopping
                                | RuntimePhase::Stopped
                        ) | None
                    )),
                );
            transport
        });
    if show_metrics {
        shell = shell.with_child(metrics_group(palette, view, width));
    }
    shell = shell
        .with_child(console_button(palette, view, 28.0))
        .with_child(icon_button(
            "runtime.shell.compact",
            UiIconId::ChevronDown,
            "runtime.shell.compact",
            "runtime.shell.compact",
            26.0,
            tokens.text_muted,
            "runtime-shell-button",
        ))
        .with_child(icon_button(
            "runtime.shell.menu",
            UiIconId::More,
            "runtime.menu.toggle",
            "runtime.menu.toggle",
            26.0,
            tokens.text_muted,
            "runtime-shell-button",
        ))
        .with_child(window_controls(palette))
        .with_child({
            let divider = UiNode::new("runtime.shell.divider", UiNodeKind::Panel)
                .with_layout(UiLayout::absolute(UiRect::new(
                    0.0,
                    SHELL_HEIGHT - 1.0,
                    width,
                    1.0,
                )))
                .with_style(UiStyle {
                    fill: tokens.border,
                    ..UiStyle::transparent()
                });
            divider
        });
    shell
}

fn compact_pill(palette: StudioUiPalette, view: &RuntimeShellView<'_>, width: f32) -> UiNode {
    let tokens = palette.tokens();
    let pill_width = width.clamp(180.0, 320.0);
    UiNode::new("runtime.shell.compact", UiNodeKind::Toolbar)
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            gap: 8.0,
            padding: UiSpacing::xy(12.0, 0.0),
            ..UiLayout::absolute(UiRect::new(
                (width - pill_width) * 0.5,
                8.0,
                pill_width,
                COMPACT_PILL_HEIGHT,
            ))
        })
        .with_style(UiStyle {
            fill: with_alpha(tokens.surface_raised, 232),
            border: tokens.border,
            text: tokens.text,
            border_width: 1.0,
            radius: COMPACT_PILL_HEIGHT * 0.5,
            opacity: 1.0,
        })
        .with_child({
            let mut blocker = UiNode::new("runtime.shell.compact.input-blocker", UiNodeKind::Panel)
                .with_layout(UiLayout::absolute(UiRect::new(
                    0.0,
                    0.0,
                    pill_width,
                    COMPACT_PILL_HEIGHT,
                )))
                .with_style(UiStyle::transparent());
            blocker.interactive = true;
            blocker
        })
        .with_child(dot(
            "runtime.shell.compact.dot",
            phase_color(tokens, view.phase),
            8.0,
        ))
        .with_child(
            UiNode::new("runtime.shell.compact.phase", UiNodeKind::Label)
                .with_text_key(phase_key(view.phase))
                .with_text_style(caption_style(tokens.text_muted))
                .with_layout(UiLayout::fit_content()),
        )
        .with_child(
            UiNode::new("runtime.shell.compact.drag", UiNodeKind::Panel)
                .with_layout(UiLayout {
                    grow: 1.0,
                    ..UiLayout::fill(UiFlow::None)
                })
                .with_event(UiEventBinding::command(
                    UiEventKind::DragStart,
                    "window.drag",
                ))
                .with_event(UiEventBinding::command(
                    UiEventKind::DoubleClick,
                    "window.maximize",
                )),
        )
        .with_child(primary_button(
            palette,
            &RuntimeToolbarState {
                phase: view.phase,
                can_launch: view.can_launch,
                instances: view.instances,
            },
            28.0,
        ))
        .with_child(console_button(palette, view, 28.0))
        .with_child(icon_button(
            "runtime.shell.compact.expand",
            UiIconId::ChevronDown,
            "runtime.shell.expand",
            "runtime.shell.expand",
            24.0,
            tokens.text_muted,
            "runtime-shell-button",
        ))
        .with_accessibility_selected(view.error_count > 0)
}

fn menu_panel(palette: StudioUiPalette, view: &RuntimeShellView<'_>, width: f32) -> Option<UiNode> {
    if !view.menu_open {
        return None;
    }
    let tokens = palette.tokens();
    let mut menu = UiNode::new("runtime.shell.menu-panel", UiNodeKind::Menu)
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            padding: UiSpacing::xy(4.0, 4.0),
            gap: 2.0,
            z_index: 20,
            ..UiLayout::absolute(UiRect::new(
                (width - 210.0).max(8.0),
                SHELL_HEIGHT + 4.0,
                202.0,
                104.0,
            ))
        })
        .with_style(UiStyle {
            fill: tokens.surface,
            border: tokens.border,
            text: tokens.text,
            border_width: 1.0,
            radius: 8.0,
            opacity: 1.0,
        });
    for (index, (key, command)) in [
        ("runtime.reload", "runtime.reload"),
        ("runtime.copy_report", "runtime.copy_report"),
        ("runtime.console.toggle", "runtime.console.toggle"),
    ]
    .into_iter()
    .enumerate()
    {
        menu = menu.with_child(
            UiNode::new(
                format!("runtime.shell.menu-item.{index}"),
                UiNodeKind::Button,
            )
            .with_class("runtime-menu-item")
            .with_layout(UiLayout {
                flow: UiFlow::Row,
                align_items: UiAlign::Center,
                padding: UiSpacing::xy(8.0, 0.0),
                ..UiLayout::fixed(194.0, 28.0)
            })
            .with_text_key(key)
            .with_text_style(UiTextStyle::button(tokens.text))
            .with_accessibility_role(UiAccessibilityRole::MenuItem)
            .focusable()
            .with_event(UiEventBinding::command(UiEventKind::Click, command)),
        );
    }
    Some(menu)
}

fn console_filter_button(
    palette: StudioUiPalette,
    view: &RuntimeShellView<'_>,
    filter: RuntimeLogFilter,
) -> UiNode {
    let tokens = palette.tokens();
    let active = view.filter == filter;
    let count = match filter {
        RuntimeLogFilter::All => view.total_entries,
        RuntimeLogFilter::Scripts => view.script_count,
        RuntimeLogFilter::Errors => view.error_count,
    };
    let mut node = UiNode::new(
        format!("runtime.console.filter.{}", filter.slug()),
        UiNodeKind::Button,
    )
    .with_class(if active {
        "runtime-tab runtime-tab-active"
    } else {
        "runtime-tab"
    })
    .with_layout(UiLayout {
        flow: UiFlow::Row,
        align_items: UiAlign::Center,
        padding: UiSpacing::xy(7.0, 0.0),
        gap: 4.0,
        ..UiLayout::fixed(0.0, 22.0).with_width_mode(UiSizeMode::FitContent)
    })
    .with_style(UiStyle {
        fill: if active {
            tokens.surface_raised
        } else {
            [0; 4]
        },
        radius: 4.0,
        ..UiStyle::transparent()
    })
    .with_accessibility_role(UiAccessibilityRole::Tab)
    .with_accessibility_selected(active)
    .focusable()
    .with_event(UiEventBinding::command(
        UiEventKind::Click,
        format!("runtime.console.filter.{}", filter.slug()),
    ))
    .with_child(
        UiNode::new(
            format!("runtime.console.filter.{}.label", filter.slug()),
            UiNodeKind::Label,
        )
        .with_text_key(filter.key())
        .with_text_style(caption_style(if active {
            tokens.text
        } else {
            tokens.text_muted
        }))
        .with_layout(UiLayout::fit_content()),
    );
    if count > 0 {
        node = node.with_child(text_label(
            format!("runtime.console.filter.{}.count", filter.slug()),
            count.to_string(),
            mono_style(tokens.text_muted),
        ));
    }
    node
}

fn log_row(palette: StudioUiPalette, entry: &RuntimeLogEntry, index: usize) -> UiNode {
    let tokens = palette.tokens();
    let color = match entry.level {
        raf_runtime::wire::RuntimeDiagnosticSeverity::Info => tokens.text_muted,
        raf_runtime::wire::RuntimeDiagnosticSeverity::Warning => tokens.warning,
        raf_runtime::wire::RuntimeDiagnosticSeverity::Error => tokens.danger,
    };
    let message = entry
        .detail
        .as_deref()
        .filter(|detail| !detail.is_empty())
        .map_or_else(
            || entry.message.clone(),
            |detail| format!("{} · {detail}", entry.message),
        );
    UiNode::new(format!("runtime.console.row.{index}"), UiNodeKind::Panel)
        .with_class("runtime-log-row")
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            gap: 7.0,
            padding: UiSpacing::xy(4.0, 0.0),
            ..UiLayout::fixed(0.0, 22.0).with_width_mode(UiSizeMode::Fill)
        })
        .with_tooltip_value(entry.line_for_clipboard())
        .with_child(separator(
            &format!("runtime.console.row.{index}.severity"),
            color,
            2.0,
            14.0,
        ))
        .with_child(
            UiNode::new(
                format!("runtime.console.row.{index}.time"),
                UiNodeKind::Label,
            )
            .with_text_value(entry.time_label())
            .with_text_style(mono_style(tokens.text_muted))
            .with_layout(UiLayout::fixed(48.0, 18.0)),
        )
        .with_child(
            UiNode::new(
                format!("runtime.console.row.{index}.source"),
                UiNodeKind::Label,
            )
            .with_text_value(entry.source.clone())
            .with_text_overflow(UiTextOverflow::Ellipsis)
            .with_text_style(mono_style(tokens.text_muted))
            .with_layout(UiLayout::fixed(150.0, 18.0)),
        )
        .with_child(
            UiNode::new(
                format!("runtime.console.row.{index}.message"),
                UiNodeKind::Label,
            )
            .with_text_value(message)
            .with_text_overflow(UiTextOverflow::Ellipsis)
            .with_text_style(mono_style(color))
            .with_layout(UiLayout {
                grow: 1.0,
                ..UiLayout::fixed(0.0, 18.0).with_width_mode(UiSizeMode::Fill)
            }),
        )
}

fn console_header(palette: StudioUiPalette, view: &RuntimeShellView<'_>) -> UiNode {
    let tokens = palette.tokens();
    let mut header = UiNode::new("runtime.console.header", UiNodeKind::Toolbar)
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            gap: 6.0,
            padding: UiSpacing::xy(8.0, 0.0),
            ..UiLayout::fixed(0.0, 30.0).with_width_mode(UiSizeMode::Fill)
        })
        .with_child(icon_panel(
            "runtime.console.header.icon",
            UiIconId::Console,
            tokens.accent,
            16.0,
        ))
        .with_child(
            UiNode::new("runtime.console.title", UiNodeKind::Label)
                .with_text_key("runtime.console.title")
                .with_text_style(caption_style(tokens.text))
                .with_layout(UiLayout::fit_content()),
        )
        .with_child(separator(
            "runtime.console.header.separator",
            tokens.border,
            1.0,
            14.0,
        ));
    for filter in [
        RuntimeLogFilter::All,
        RuntimeLogFilter::Scripts,
        RuntimeLogFilter::Errors,
    ] {
        header = header.with_child(console_filter_button(palette, view, filter));
    }
    header = header
        .with_child(
            UiNode::new("runtime.console.header.spacer", UiNodeKind::Panel).with_layout(UiLayout {
                grow: 1.0,
                ..UiLayout::fill(UiFlow::None)
            }),
        )
        .with_child(icon_button(
            "runtime.console.clear",
            UiIconId::Trash,
            "runtime.console.clear",
            "runtime.console.clear",
            24.0,
            tokens.text_muted,
            "runtime-shell-button",
        ))
        .with_child(icon_button(
            "runtime.console.copy",
            UiIconId::Copy,
            "runtime.console.copy",
            "runtime.console.copy",
            24.0,
            tokens.text_muted,
            "runtime-shell-button",
        ))
        .with_child(icon_button(
            "runtime.console.collapse",
            UiIconId::ChevronDown,
            "runtime.console.collapse",
            "runtime.console.collapse",
            24.0,
            tokens.text_muted,
            "runtime-shell-button",
        ))
        .with_child(icon_button(
            "runtime.console.close",
            UiIconId::Close,
            "runtime.console.close",
            "runtime.console.close",
            24.0,
            tokens.text_muted,
            "runtime-shell-button",
        ));
    header
}

fn console_open(
    palette: StudioUiPalette,
    view: &RuntimeShellView<'_>,
    width: f32,
    height: f32,
) -> UiNode {
    let tokens = palette.tokens();
    let drawer_height = (height * 0.34).clamp(150.0, 280.0);
    let mut entries =
        UiNode::scroll_view("runtime.console.entries", raf_ui::UiScrollAxis::Vertical).with_layout(
            UiLayout {
                flow: UiFlow::Column,
                padding: UiSpacing::xy(6.0, 4.0),
                gap: 1.0,
                overflow: raf_ui::UiOverflow::ScrollY,
                ..UiLayout::fill(UiFlow::Column)
            },
        );
    if view.entries.is_empty() {
        entries = entries.with_child(
            UiNode::new("runtime.console.empty", UiNodeKind::Label)
                .with_text_key("runtime.console.empty")
                .with_text_style(caption_style(tokens.text_muted))
                .with_layout(UiLayout {
                    justify_content: UiJustify::Center,
                    align_items: UiAlign::Center,
                    ..UiLayout::fixed(0.0, 48.0).with_width_mode(UiSizeMode::Fill)
                }),
        );
    } else {
        // Newest first keeps the line that opened the console visible without
        // depending on a host-side scroll offset.
        for (index, entry) in view.entries.iter().rev().enumerate() {
            entries = entries.with_child(log_row(palette, entry, index));
        }
    }
    UiNode::new("runtime.console", UiNodeKind::Panel)
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            z_index: 12,
            ..UiLayout::absolute(UiRect::new(
                0.0,
                height - drawer_height,
                width,
                drawer_height,
            ))
        })
        .with_child({
            let mut blocker = UiNode::new("runtime.console.input-blocker", UiNodeKind::Panel)
                .with_layout(UiLayout::absolute(UiRect::new(
                    0.0,
                    0.0,
                    width,
                    drawer_height,
                )))
                .with_style(UiStyle::transparent());
            blocker.interactive = true;
            blocker
        })
        .with_style(UiStyle {
            fill: with_alpha(tokens.surface, 247),
            border: tokens.border,
            text: tokens.text,
            border_width: 1.0,
            radius: 0.0,
            opacity: 1.0,
        })
        .with_child(console_header(palette, view))
        .with_child(separator(
            "runtime.console.header.divider",
            tokens.border,
            width,
            1.0,
        ))
        .with_child(entries)
}

fn console_strip(
    palette: StudioUiPalette,
    view: &RuntimeShellView<'_>,
    width: f32,
    height: f32,
) -> UiNode {
    let tokens = palette.tokens();
    let latest = view.entries.last();
    let summary = latest.map_or_else(
        || t("runtime.console.empty", view.language),
        |entry| entry.message.clone(),
    );
    UiNode::new("runtime.console.strip", UiNodeKind::Toolbar)
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            gap: 8.0,
            padding: UiSpacing::xy(8.0, 0.0),
            z_index: 12,
            ..UiLayout::absolute(UiRect::new(
                0.0,
                height - CONSOLE_STRIP_HEIGHT,
                width,
                CONSOLE_STRIP_HEIGHT,
            ))
        })
        .with_style(UiStyle {
            fill: with_alpha(tokens.surface, 242),
            border: tokens.border,
            text: tokens.text,
            border_width: 1.0,
            radius: 0.0,
            opacity: 1.0,
        })
        .with_child({
            let mut blocker = UiNode::new("runtime.console.strip.input-blocker", UiNodeKind::Panel)
                .with_layout(UiLayout::absolute(UiRect::new(
                    0.0,
                    0.0,
                    width,
                    CONSOLE_STRIP_HEIGHT,
                )))
                .with_style(UiStyle::transparent());
            blocker.interactive = true;
            blocker
        })
        .with_child(icon_panel(
            "runtime.console.strip.icon",
            UiIconId::Console,
            tokens.accent,
            15.0,
        ))
        .with_child(
            UiNode::new("runtime.console.strip.title", UiNodeKind::Label)
                .with_text_key("runtime.console.title")
                .with_text_style(caption_style(tokens.text))
                .with_layout(UiLayout::fit_content()),
        )
        .with_child(text_label(
            "runtime.console.strip.counts",
            format!("{} / {}", view.error_count, view.total_entries),
            mono_style(if view.error_count > 0 {
                tokens.danger
            } else {
                tokens.text_muted
            }),
        ))
        .with_child(
            UiNode::new("runtime.console.strip.summary", UiNodeKind::Label)
                .with_tooltip_value(summary.clone())
                .with_text_value(summary)
                .with_text_overflow(UiTextOverflow::Ellipsis)
                .with_text_style(mono_style(tokens.text_muted))
                .with_layout(UiLayout {
                    grow: 1.0,
                    ..UiLayout::fixed(0.0, 18.0).with_width_mode(UiSizeMode::Fill)
                }),
        )
        .with_child(icon_button(
            "runtime.console.strip.expand",
            UiIconId::ChevronDown,
            "runtime.console.expand",
            "runtime.console.expand",
            24.0,
            tokens.text_muted,
            "runtime-shell-button",
        ))
        .with_child(icon_button(
            "runtime.console.strip.close",
            UiIconId::Close,
            "runtime.console.close",
            "runtime.console.close",
            24.0,
            tokens.text_muted,
            "runtime-shell-button",
        ))
}

fn error_banner(
    palette: StudioUiPalette,
    view: &RuntimeShellView<'_>,
    width: f32,
    height: f32,
) -> Option<UiNode> {
    if view.error_count == 0 || view.console != RuntimeConsolePresentation::Closed {
        return None;
    }
    let tokens = palette.tokens();
    let latest = view
        .entries
        .iter()
        .rev()
        .find(|entry| entry.is_error())
        .map(|entry| entry.message.clone())
        .unwrap_or_else(|| t("runtime.failed", view.language));
    Some(
        UiNode::new("runtime.shell.error-banner", UiNodeKind::Button)
            .with_class("runtime-error-banner")
            .with_layout(UiLayout {
                flow: UiFlow::Row,
                align_items: UiAlign::Center,
                gap: 8.0,
                padding: UiSpacing::xy(10.0, 0.0),
                z_index: 8,
                ..UiLayout::absolute(UiRect::new(
                    10.0,
                    height - 44.0,
                    (width - 20.0).max(120.0),
                    32.0,
                ))
            })
            .with_style(UiStyle {
                fill: with_alpha(tokens.surface_raised, 240),
                border: tokens.danger,
                text: tokens.text,
                border_width: 1.0,
                radius: 6.0,
                opacity: 1.0,
            })
            .with_accessibility_role(UiAccessibilityRole::Button)
            .focusable()
            .with_event(UiEventBinding::command(
                UiEventKind::Click,
                "runtime.console.toggle",
            ))
            .with_child(icon_panel(
                "runtime.shell.error-banner.icon",
                UiIconId::Error,
                tokens.danger,
                16.0,
            ))
            .with_child(
                UiNode::new("runtime.shell.error-banner.text", UiNodeKind::Label)
                    .with_tooltip_value(latest.clone())
                    .with_text_value(latest)
                    .with_text_overflow(UiTextOverflow::Ellipsis)
                    .with_text_style(caption_style(tokens.text))
                    .with_layout(UiLayout {
                        grow: 1.0,
                        ..UiLayout::fixed(0.0, 18.0).with_width_mode(UiSizeMode::Fill)
                    }),
            )
            .with_child(text_label(
                "runtime.shell.error-banner.count",
                format!("{}", view.error_count),
                mono_style(tokens.danger),
            )),
    )
}

/// Builds the complete separate-window runtime surface.
pub fn player_surface(
    palette: StudioUiPalette,
    view: &RuntimeShellView<'_>,
    size: [u32; 2],
) -> UiSurface {
    let tokens = palette.tokens();
    let width = size[0] as f32;
    let height = size[1] as f32;
    let mut root = UiNode::new("runtime.player.root", UiNodeKind::Root)
        .with_layout(UiLayout::fill(UiFlow::None))
        .with_style(UiStyle::transparent());
    if view.compact {
        root = root.with_child(compact_pill(palette, view, width));
    } else {
        root = root.with_child(full_shell(palette, view, width));
        if view.menu_open {
            let mut scrim = UiNode::new("runtime.shell.menu-scrim", UiNodeKind::Panel)
                .with_layout(UiLayout::absolute(UiRect::new(
                    0.0,
                    SHELL_HEIGHT,
                    width,
                    (height - SHELL_HEIGHT).max(1.0),
                )))
                .with_style(UiStyle::transparent())
                .with_event(UiEventBinding::command(
                    UiEventKind::Click,
                    "runtime.menu.toggle",
                ));
            scrim.interactive = true;
            root = root.with_child(scrim);
        }
        if let Some(menu) = menu_panel(palette, view, width) {
            root = root.with_child(menu);
        }
    }
    if let Some(text) = view.debug_text {
        root = root.with_child(
            UiNode::new("runtime.player.debug", UiNodeKind::Panel)
                .with_layout(UiLayout {
                    flow: UiFlow::Column,
                    padding: UiSpacing::xy(8.0, 4.0),
                    ..UiLayout::absolute(UiRect::new(
                        10.0,
                        SHELL_HEIGHT + 6.0,
                        (width - 20.0).clamp(120.0, 520.0),
                        48.0,
                    ))
                })
                .with_style(UiStyle {
                    fill: with_alpha(tokens.surface_alt, 220),
                    radius: 5.0,
                    ..UiStyle::transparent()
                })
                .with_child(
                    UiNode::new("runtime.player.debug.label", UiNodeKind::Label)
                        .with_layout(UiLayout::fixed(240.0, 18.0))
                        .with_text_key("runtime.debug_development")
                        .with_text_style(caption_style(tokens.text_muted)),
                )
                .with_child(
                    UiNode::new("runtime.player.debug.values", UiNodeKind::Label)
                        .with_layout(UiLayout::fixed(0.0, 18.0).with_width_mode(UiSizeMode::Fill))
                        .with_text_value(text)
                        .with_text_overflow(UiTextOverflow::Ellipsis)
                        .with_text_style(mono_style(tokens.text)),
                ),
        );
    }
    if view.missing_camera {
        root = root.with_child(
            UiNode::new("runtime.player.no-camera", UiNodeKind::Panel)
                .with_layout(UiLayout {
                    flow: UiFlow::Column,
                    justify_content: UiJustify::Center,
                    align_items: UiAlign::Center,
                    padding: UiSpacing::xy(20.0, 12.0),
                    ..UiLayout::absolute(UiRect::new(
                        (width * 0.5 - 260.0).max(16.0),
                        height * 0.5 - 55.0,
                        (width - 32.0).min(520.0),
                        110.0,
                    ))
                })
                .with_style(UiStyle {
                    fill: with_alpha(tokens.surface_alt, 220),
                    border: tokens.border,
                    border_width: 1.0,
                    radius: 8.0,
                    ..UiStyle::transparent()
                })
                .with_child(
                    UiNode::new("runtime.player.no-camera.text", UiNodeKind::Label)
                        .with_text_key("runtime.no_camera")
                        .with_text_overflow(UiTextOverflow::Wrap)
                        .with_layout(UiLayout::fixed(0.0, 86.0).with_width_mode(UiSizeMode::Fill))
                        .with_text_style(UiTextStyle::body(tokens.text_muted)),
                ),
        );
    }
    if view.diagnostics {
        if let Some(error) = view
            .entries
            .iter()
            .rev()
            .find(|entry| entry.is_error())
            .map(|entry| entry.message.as_str())
        {
            root = root.with_child(
                UiNode::new("runtime.player.error", UiNodeKind::Label)
                    .with_text_value(error)
                    .selectable_text()
                    .with_text_overflow(UiTextOverflow::Wrap)
                    .with_layout(UiLayout::absolute(UiRect::new(
                        16.0,
                        SHELL_HEIGHT + 56.0,
                        width - 32.0,
                        70.0,
                    )))
                    .with_text_style(UiTextStyle::body(tokens.danger)),
            );
        }
    }
    if let Some(banner) = error_banner(palette, view, width, height) {
        root = root.with_child(banner);
    }
    match view.console {
        RuntimeConsolePresentation::Closed => {}
        RuntimeConsolePresentation::Strip => {
            root = root.with_child(console_strip(palette, view, width, height));
        }
        RuntimeConsolePresentation::Open => {
            root = root.with_child(console_open(palette, view, width, height));
        }
    }
    let mut surface = UiSurface::new("runtime.player", palette, root);
    surface.style_sheet = runtime_control_styles(palette);
    surface
}

pub fn runtime_control_styles(palette: StudioUiPalette) -> raf_ui::UiStyleSheet {
    use raf_ui::{UiStylePatch, UiStyleRule, UiStyleRuleState as State, UiStyleSelector};
    let tokens = palette.tokens();
    let rule = |class: &str, state, patch| {
        UiStyleRule::new(UiStyleSelector::Class(class.into()), patch).when(state)
    };
    let button = |class: &str, patches: &mut Vec<UiStyleRule>| {
        patches.push(rule(
            class,
            State::Hovered,
            UiStylePatch {
                fill: Some(tokens.selection),
                ..Default::default()
            },
        ));
        patches.push(rule(
            class,
            State::Focused,
            UiStylePatch {
                border: Some(tokens.focus),
                border_width: Some(1.0),
                ..Default::default()
            },
        ));
        patches.push(rule(
            class,
            State::Active,
            UiStylePatch {
                fill: Some(tokens.selection),
                ..Default::default()
            },
        ));
    };
    let mut rules = Vec::new();
    for class in [
        "runtime-primary",
        "runtime-transport",
        "runtime-shell-button",
        "runtime-console-button",
        "runtime-tab",
        "runtime-menu-item",
        "runtime-window-button",
        "runtime-error-banner",
    ] {
        button(class, &mut rules);
    }
    rules.push(rule(
        "runtime-disabled",
        State::Always,
        UiStylePatch {
            opacity: Some(0.45),
            ..Default::default()
        },
    ));
    rules.push(rule(
        "runtime-primary-accent",
        State::Hovered,
        UiStylePatch {
            fill: Some(tokens.accent_hot),
            ..Default::default()
        },
    ));
    rules.push(rule(
        "runtime-window-close",
        State::Hovered,
        UiStylePatch {
            fill: Some(tokens.danger),
            ..Default::default()
        },
    ));
    raf_ui::UiStyleSheet { rules }
}

pub fn phase_key(phase: Option<RuntimePhase>) -> &'static str {
    match phase {
        None => "runtime.idle",
        Some(RuntimePhase::Preparing) => "runtime.preparing",
        Some(RuntimePhase::Running) => "runtime.running",
        Some(RuntimePhase::Paused) => "runtime.paused",
        Some(RuntimePhase::Stopping) => "runtime.stopping",
        Some(RuntimePhase::Stopped) => "runtime.stopped",
        Some(RuntimePhase::Failed) => "runtime.failed",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view<'a>(entries: &'a [RuntimeLogEntry]) -> RuntimeShellView<'a> {
        RuntimeShellView {
            project_name: "TerrainCheck",
            phase: Some(RuntimePhase::Running),
            can_launch: false,
            instances: 1,
            fps: 60,
            frame_ms: 16.6,
            elapsed_secs: 65.0,
            fixed_hz: 60,
            entities: 12,
            scripts: 2,
            camera_mode: "3D",
            compact: false,
            console: RuntimeConsolePresentation::Closed,
            filter: RuntimeLogFilter::All,
            entries,
            error_count: 0,
            warning_count: 0,
            total_entries: entries.len(),
            script_count: entries.iter().filter(|entry| entry.is_script()).count(),
            menu_open: false,
            missing_camera: false,
            diagnostics: true,
            debug_text: None,
            language: Language::English,
        }
    }

    fn find<'a>(node: &'a UiNode, id: &str) -> Option<&'a UiNode> {
        if node.id == id {
            return Some(node);
        }
        node.children.iter().find_map(|child| find(child, id))
    }

    #[test]
    fn transport_has_one_primary_control_in_the_same_slot() {
        for (phase, icon, command) in [
            (
                Some(RuntimePhase::Running),
                UiIconId::Pause,
                "runtime.pause",
            ),
            (Some(RuntimePhase::Paused), UiIconId::Play, "runtime.resume"),
            (
                Some(RuntimePhase::Preparing),
                UiIconId::Stop,
                "runtime.stop",
            ),
        ] {
            let root = runtime_controls(
                StudioUiPalette::IndustrialDark,
                &RuntimeToolbarState {
                    phase,
                    can_launch: false,
                    instances: 1,
                },
            );
            let primary = find(&root, "runtime.control.primary").unwrap();
            let icon_node = find(primary, "runtime.control.primary.icon").unwrap();
            assert_eq!(icon_node.icon.unwrap().id, icon);
            assert!(primary.event_handlers.iter().any(|binding| {
                matches!(&binding.action, raf_ui::UiAction::Command { name } if name == command)
            }));
            assert!(!root
                .children
                .iter()
                .any(|node| node.id == "runtime.control.pause"));
        }
    }

    #[test]
    fn compact_pill_keeps_primary_console_and_expand_actions() {
        let entries = [];
        let mut view = view(&entries);
        view.compact = true;
        let surface = player_surface(StudioUiPalette::IndustrialDark, &view, [960, 600]);
        for id in [
            "runtime.shell.compact",
            "runtime.shell.compact.expand",
            "runtime.shell.console",
            "runtime.control.primary",
        ] {
            assert!(find(&surface.root, id).is_some(), "missing {id}");
        }
        assert!(find(&surface.root, "runtime.shell.menu").is_none());
    }

    #[test]
    fn open_console_exposes_all_three_filters_and_entries() {
        let entries = [RuntimeLogEntry {
            at_ms: 65_000,
            level: raf_runtime::wire::RuntimeDiagnosticSeverity::Info,
            source: "player.rhai".into(),
            code: "runtime.script.log".into(),
            message: "hello".into(),
            detail: None,
        }];
        let mut view = view(&entries);
        view.console = RuntimeConsolePresentation::Open;
        let surface = player_surface(StudioUiPalette::IndustrialDark, &view, [1280, 720]);
        for id in [
            "runtime.console.filter.all",
            "runtime.console.filter.scripts",
            "runtime.console.filter.errors",
            "runtime.console.row.0",
        ] {
            assert!(find(&surface.root, id).is_some(), "missing {id}");
        }
    }

    #[test]
    fn runtime_locale_keys_exist_in_both_languages() {
        for key in [
            "runtime.play",
            "runtime.pause",
            "runtime.resume",
            "runtime.step",
            "runtime.stop",
            "runtime.retry",
            "runtime.console.title",
            "runtime.console.toggle",
            "runtime.console.filter_all",
            "runtime.console.filter_scripts",
            "runtime.console.filter_errors",
            "runtime.console.empty",
            "runtime.console.clear",
            "runtime.console.copy",
            "runtime.console.collapse",
            "runtime.console.expand",
            "runtime.console.close",
            "runtime.shell.expand",
            "runtime.shell.compact",
            "runtime.window.minimize",
            "runtime.window.maximize",
            "runtime.window.close",
            "runtime.copy_report",
            "runtime.menu.toggle",
            "runtime.camera_mode",
            "runtime.entities_short",
            "runtime.scripts_short",
        ] {
            for language in [Language::English, Language::Spanish] {
                assert_ne!(t(key, language), key, "{key} missing for {language:?}");
            }
        }
    }
}

/// Binds a live value to a text slot without overriding authored copy.
fn interaction_bind(card: &mut raf_ui::UiNode, id: &str, default: &str, content: String) {
    if let Some(node) = card.find_mut(id) {
        // Explicit text in Interfaces overrides the live placeholder.
        if node.text_key.as_deref() == Some(default) && node.text_value.is_none() {
            node.text_key = None;
            node.text_value = Some(content);
        }
    }
}

pub(crate) fn interaction_panel(
    surface: &mut UiSurface,
    template: &UiNode,
    prompt: &raf_runtime::world::InteractionPrompt,
    size: [u32; 2],
    lang: Language,
) {
    // Projects authored before the frameless focus HUD keep their old card
    // node; fall back to the current preset so the runtime always has the new
    // focus/action/target slots to bind.
    let mut card = if template.find("interaction.target").is_some() {
        template.clone()
    } else {
        raf_ui::prompt::preset()
    };
    if let Some(anchor) = card.layout.anchored.as_mut() {
        anchor.size[0] = anchor.size[0].min((size[0] as f32 - anchor.offset[0].abs() - 4.).max(1.));
        for node in &mut card.children {
            if let Some(rect) = node.layout.rect.as_mut() {
                rect.width = rect.width.min((anchor.size[0] - rect.x - 6.).max(1.));
            }
        }
    }
    let action_label = |raw: &str| -> String {
        match raw.trim().to_ascii_lowercase().as_str() {
            "toggle" => t("starter.toggle", lang),
            _ => raw.trim().to_string(),
        }
    };
    let listing = prompt.mode == raf_runtime::world::InteractionMode::All;
    let hint = if !prompt.close {
        t("starter.closer", lang)
    } else if prompt.focused {
        t(if prompt.auto { "starter.press" } else { "starter.focused" }, lang)
            .replace("{key}", &prompt.key)
    } else if listing {
        t("starter.hint_list", lang)
    } else if prompt
        .binding
        .split(',')
        .any(|part| part.trim() == "mouse:1")
    {
        t("starter.focus_hint", lang)
    } else if prompt
        .binding
        .split(',')
        .any(|part| part.trim() == "pad:1")
    {
        t("starter.focus_pad_hint", lang)
    } else {
        t("starter.focus_custom", lang).replace("{key}", &prompt.binding.to_uppercase())
    };
    interaction_bind(&mut card, "interaction.hint", "starter.focus_hint", hint);
    interaction_bind(
        &mut card,
        "interaction.target.name",
        "starter.target_preview",
        prompt.name.to_uppercase(),
    );
    // The focus mode lists the actions of the focused target once the player
    // is close enough. The listing mode lists every reachable target.
    let show_actions = listing || (prompt.close && (prompt.focused || prompt.auto));
    let defaults = [
        ("starter.action1_preview", "starter.key_preview"),
        ("starter.action2_preview", "starter.key2_preview"),
        ("starter.action3_preview", "starter.key3_preview"),
    ];
    let mut visible_rows = 0usize;
    for (index, (label_default, key_default)) in defaults.into_iter().enumerate() {
        let row_id = format!("interaction.action.{index}");
        let row = prompt.rows.get(index);
        let visible = show_actions && row.is_some();
        if let Some(node) = card.find_mut(&row_id) {
            node.hidden = !visible;
        }
        let Some(row) = row else { continue };
        visible_rows += 1;
        let label = action_label(&row.label).to_uppercase();
        let key = row
            .keys
            .first()
            .map(|key| key.to_uppercase())
            .unwrap_or_default();
        interaction_bind(&mut card, &format!("{row_id}.label"), label_default, label);
        interaction_bind(&mut card, &format!("{row_id}.key"), key_default, key);
        // A duplicated action key is disambiguated with a second glyph.
        let compound = row.keys.len() > 1;
        if let Some(node) = card.find_mut(&format!("{row_id}.plus")) {
            node.hidden = !compound;
        }
        if let Some(node) = card.find_mut(&format!("{row_id}.extra")) {
            node.hidden = !compound;
        }
        if compound {
            interaction_bind(
                &mut card,
                &format!("{row_id}.plus"),
                "starter.key_separator",
                t("starter.key_separator", lang),
            );
            interaction_bind(
                &mut card,
                &format!("{row_id}.extra"),
                "starter.key3_preview",
                row.keys[1].to_uppercase(),
            );
        }
    }
    // The HUD only occupies the rows it actually shows, so the invisible
    // frame never blocks the world behind it.
    if let Some(anchor) = card.layout.anchored.as_mut() {
        anchor.size[1] = 66. + visible_rows as f32 * 21.;
    }
    surface.root.children.push(card);
}
