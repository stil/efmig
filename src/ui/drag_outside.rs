//! Lets a drag go on when the pointer leaves the window.

use eframe::egui::{Context, Event, Plugin, PointerButton, RawInput, ViewportId};

/// egui forgets what is being dragged when it hears that the pointer is gone, although the system
/// still reports where it moves until the button is released. A scroll bar at the edge of the
/// window would then get stuck halfway. So this holds that event back until the release.
#[derive(Default)]
pub struct DragOutside {
    held: Vec<(ViewportId, PointerButton)>,
}

impl Plugin for DragOutside {
    fn debug_name(&self) -> &'static str {
        "drag outside"
    }

    fn input_hook(&mut self, _ctx: &Context, input: &mut RawInput) {
        // A finger that is gone does not come back.
        if input
            .events
            .iter()
            .any(|e| matches!(e, Event::Touch { .. }))
        {
            self.held.clear();
            return;
        }
        let window = input.viewport_id;
        for event in std::mem::take(&mut input.events) {
            let holding =
                |held: &[(ViewportId, PointerButton)]| held.iter().any(|(id, _)| *id == window);
            let mut gone = false;
            match event {
                Event::PointerGone if holding(&self.held) => continue,
                Event::PointerButton {
                    button,
                    pressed: true,
                    ..
                } => {
                    self.held.push((window, button));
                }
                Event::PointerButton { pos, button, .. } => {
                    self.held.retain(|held| *held != (window, button));
                    gone = !holding(&self.held)
                        && input.screen_rect.is_some_and(|rect| !rect.contains(pos));
                }
                // The release may go to another application.
                Event::WindowFocused(false) => self.held.retain(|(id, _)| *id != window),
                _ => {}
            }
            input.events.push(event);
            if gone {
                input.events.push(Event::PointerGone);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use eframe::egui::{Modifiers, Pos2, Rect, pos2, vec2};

    use super::*;

    const INSIDE: Pos2 = pos2(50.0, 50.0);
    const OUTSIDE: Pos2 = pos2(50.0, 150.0);

    fn button(pos: Pos2, pressed: bool) -> Event {
        Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }

    /// What egui gets to see of `events`, each in a frame of its own.
    fn passed_on(events: &[Event]) -> Vec<Event> {
        let mut plugin = DragOutside::default();
        let mut seen = Vec::new();
        for event in events {
            let mut input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(100.0, 100.0))),
                events: vec![event.clone()],
                ..RawInput::default()
            };
            plugin.input_hook(&Context::default(), &mut input);
            seen.extend(input.events);
        }
        seen
    }

    #[test]
    fn the_pointer_is_gone_only_after_the_release() {
        use Event::{PointerGone, PointerMoved};
        let (press, moved) = (button(INSIDE, true), PointerMoved(OUTSIDE));
        let outside = button(OUTSIDE, false);
        assert_eq!(
            passed_on(&[press.clone(), PointerGone, moved.clone(), outside.clone()]),
            [press.clone(), moved, outside, PointerGone]
        );
        // Back in the window before the release.
        let inside = button(INSIDE, false);
        assert_eq!(
            passed_on(&[press.clone(), PointerGone, inside.clone(), PointerGone]),
            [press, inside, PointerGone]
        );
        assert_eq!(passed_on(&[PointerGone]), [PointerGone]);
    }

    #[test]
    fn losing_focus_ends_the_drag() {
        let events = [
            button(INSIDE, true),
            Event::WindowFocused(false),
            Event::PointerGone,
        ];
        assert_eq!(passed_on(&events), events);
    }
}
