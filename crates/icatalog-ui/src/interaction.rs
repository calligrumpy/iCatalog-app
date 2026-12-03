//! Native input preferences belong to the desktop shell.
use eframe::egui;

pub(super) fn configure(ctx: &egui::Context) {
    ctx.add_plugin(TouchTransition::default());
    #[cfg(target_os = "macos")]
    {
        // AppKit may return zero before a GUI session is initialized (headless
        // tests, for example). Use a usable desktop interval in that case.
        let seconds = objc2_app_kit::NSEvent::doubleClickInterval();
        set_double_click_interval(
            ctx,
            if seconds.is_finite() && seconds > 0.0 {
                seconds
            } else {
                0.5
            },
        );
    }
}

/// egui hit-tests against the preceding frame's widgets. Give a new touch
/// contact one frame to register touch scroll surfaces and click-only assets
/// before processing its emulated pointer press. Do the same when a mouse press
/// immediately follows touch release, to restore asset drag targets. Native
/// backends batch events, so changing Sense in the press frame is already too late.
#[derive(Default)]
struct TouchTransition {
    pending: Vec<egui::Event>,
    primed_touch: Option<(egui::TouchDeviceId, egui::TouchId, egui::Pos2)>,
}

impl egui::Plugin for TouchTransition {
    fn debug_name(&self) -> &'static str {
        "iCatalog touch transition"
    }

    fn input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        if !input.focused {
            self.pending.retain(|event| {
                !matches!(
                    event,
                    egui::Event::Touch { .. }
                        | egui::Event::PointerButton { .. }
                        | egui::Event::PointerMoved(_)
                        | egui::Event::PointerGone
                        | egui::Event::MouseMoved(_)
                )
            });
            if let Some((device_id, id, pos)) = self.primed_touch.take() {
                self.pending.insert(
                    0,
                    egui::Event::Touch {
                        device_id,
                        id,
                        pos,
                        phase: egui::TouchPhase::Cancel,
                        force: None,
                    },
                );
            }
            self.pending.append(&mut input.events);
            input.events = std::mem::take(&mut self.pending);
            return;
        }
        if !self.pending.is_empty() {
            // Preserve ordering even if movement/release arrived before the
            // requested repaint. Each event is delivered exactly once.
            self.pending.append(&mut input.events);
            if let Some((device, contact, _)) = self.primed_touch.take() {
                let cancelled = self.pending.iter().any(|event| {
                    matches!(event,
                    egui::Event::Touch { device_id, id, phase: egui::TouchPhase::Cancel, .. }
                        if *device_id == device && *id == contact)
                });
                if cancelled {
                    // Native cancellation sends PointerGone, without a release.
                    // Do not start a pointer press for an already cancelled touch.
                    self.pending.remove(0);
                }
            }
            input.events = std::mem::take(&mut self.pending);
            return;
        }
        if ctx.input(|i| i.any_touches()) {
            return;
        }
        let returning_to_mouse = ctx.input(|i| {
            i.events
                .iter()
                .any(|event| matches!(event, egui::Event::Touch { .. }))
        }) && !input
            .events
            .iter()
            .any(|event| matches!(event, egui::Event::Touch { .. }));
        let mut touch_started = None;
        for (index, event) in input.events.iter().enumerate() {
            match event {
                egui::Event::Touch {
                    device_id,
                    id,
                    pos,
                    phase: egui::TouchPhase::Start,
                    ..
                } => {
                    touch_started = Some((*device_id, *id, *pos));
                }
                egui::Event::PointerButton {
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    ..
                } if touch_started.is_some() || returning_to_mouse => {
                    self.primed_touch = touch_started;
                    self.pending = input.events.split_off(index);
                    break;
                }
                _ => {}
            }
        }
    }

    fn on_end_pass(&mut self, ui: &mut egui::Ui) {
        if !self.pending.is_empty() {
            ui.ctx().request_repaint();
        }
    }
}

pub(super) fn is_touch(ui: &egui::Ui) -> bool {
    ui.input(|input| {
        input.any_touches()
            || input
                .events
                .iter()
                .any(|event| matches!(event, egui::Event::Touch { .. }))
    })
}

#[cfg(any(target_os = "macos", test))]
pub(super) fn set_double_click_interval(ctx: &egui::Context, seconds: f64) {
    if seconds.is_finite() && seconds > 0.0 {
        ctx.options_mut(|options| options.input_options.max_double_click_delay = seconds);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::Plugin as _;

    #[test]
    fn focus_loss_cancels_deferred_touch_without_dropping_text_input() {
        let ctx = egui::Context::default();
        let mut plugin = TouchTransition::default();
        let pos = egui::pos2(40.0, 50.0);
        let mut input = egui::RawInput {
            events: vec![
                egui::Event::Touch {
                    device_id: egui::TouchDeviceId(1),
                    id: egui::TouchId(1),
                    phase: egui::TouchPhase::Start,
                    pos,
                    force: None,
                },
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::Text("queued text".into()),
            ],
            ..Default::default()
        };
        plugin.input_hook(&ctx, &mut input);
        let mut lost_focus = egui::RawInput {
            focused: false,
            events: vec![egui::Event::WindowFocused(false)],
            ..Default::default()
        };
        plugin.input_hook(&ctx, &mut lost_focus);
        assert!(matches!(lost_focus.events.as_slice(), [
            egui::Event::Touch { phase: egui::TouchPhase::Cancel, .. },
            egui::Event::Text(text), egui::Event::WindowFocused(false)
        ] if text == "queued text"));
    }

    #[test]
    fn native_interval_is_applied_and_invalid_values_keep_the_previous_setting() {
        let ctx = egui::Context::default();
        set_double_click_interval(&ctx, 0.6);
        for value in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            set_double_click_interval(&ctx, value);
            assert_eq!(ctx.options(|o| o.input_options.max_double_click_delay), 0.6);
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_uses_the_system_double_click_interval() {
        let ctx = egui::Context::default();
        configure(&ctx);
        let interval = objc2_app_kit::NSEvent::doubleClickInterval();
        let interval = if interval.is_finite() && interval > 0.0 {
            interval
        } else {
            0.5
        };
        assert_eq!(
            ctx.options(|o| o.input_options.max_double_click_delay),
            interval
        );
    }
}
