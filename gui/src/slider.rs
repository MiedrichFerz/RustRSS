//! Schieberegler mit Farbverlauf: anklicken oder den Knopf mit der Maus ziehen.

use crate::style::{mix, ACCENT, RUST};
use iced::animation::Easing;
use iced::time::Instant;
use iced::widget::{container, mouse_area, Space};
use iced::{border, gradient, mouse, padding, Animation, Color, Degrees, Element, Point, Shadow, Vector};
use std::time::Duration;

const WIDTH: f32 = 44.0;
const HEIGHT: f32 = 22.0;
const KNOB: f32 = 16.0;
const PAD: f32 = (HEIGHT - KNOB) / 2.0;
const TRAVEL: f32 = WIDTH - KNOB - 2.0 * PAD;
/// Ab so vielen Pixeln gilt eine Bewegung als Ziehen statt als Klick.
const DRAG_THRESHOLD: f32 = 3.0;

#[derive(Debug, Clone, Copy)]
pub enum Event {
    Move(Point),
    Press,
    Release,
    Leave,
}

struct Drag {
    start_x: f32,
    start_pos: f32,
    pos: f32,
    moved: bool,
}

pub struct Slider {
    on: bool,
    anim: Animation<f32>,
    drag: Option<Drag>,
    mouse_x: f32,
}

impl Slider {
    pub fn new(on: bool) -> Self {
        Self { on, anim: Animation::new(target(on)), drag: None, mouse_x: 0.0 }
    }

    /// Stellung des Knopfs: 0 = links (aus), 1 = rechts (an).
    fn position(&self, now: Instant) -> f32 {
        match &self.drag {
            Some(d) => d.pos,
            None => self.anim.interpolate_with(|v| v, now),
        }
    }

    pub fn is_on(&self) -> bool {
        self.on
    }

    pub fn is_animating(&self, now: Instant) -> bool {
        self.anim.is_animating(now)
    }

    /// Lässt den Knopf von der aktuellen Stelle zur neuen Stellung gleiten.
    pub fn set(&mut self, on: bool, now: Instant) {
        let from = self.position(now);
        self.drag = None;
        self.on = on;
        self.anim = Animation::new(from)
            .duration(Duration::from_millis(180))
            .easing(Easing::EaseInOut)
            .go(target(on), now);
    }

    /// Verarbeitet eine Mausaktion. `Some` = der Nutzer hat umgeschaltet.
    pub fn update(&mut self, event: Event, now: Instant) -> Option<bool> {
        match event {
            Event::Move(p) => {
                self.mouse_x = p.x;
                if let Some(d) = &mut self.drag {
                    let dx = p.x - d.start_x;
                    d.moved |= dx.abs() > DRAG_THRESHOLD;
                    if d.moved {
                        d.pos = (d.start_pos + dx / TRAVEL).clamp(0.0, 1.0);
                    }
                }
                None
            }
            Event::Press => {
                let pos = self.position(now);
                self.drag = Some(Drag { start_x: self.mouse_x, start_pos: pos, pos, moved: false });
                None
            }
            Event::Release | Event::Leave => {
                let d = self.drag.as_ref()?;
                let on = match (d.moved, event) {
                    (true, _) => d.pos > 0.5,
                    (false, Event::Release) => !self.on,
                    // Gedrückt und ohne Ziehen hinausgefahren: nichts ändern.
                    (false, _) => self.on,
                };
                let changed = on != self.on;
                self.set(on, now);
                changed.then_some(on)
            }
        }
    }

    pub fn view<'a, M: Clone + 'a>(&self, now: Instant, on_event: impl Fn(Event) -> M + 'a) -> Element<'a, M> {
        let pos = self.position(now);
        let knob = container(Space::new().width(KNOB).height(KNOB)).style(|_| container::Style {
            background: Some(Color::WHITE.into()),
            border: border::rounded(KNOB / 2.0),
            shadow: Shadow { color: Color::from_rgba8(0, 0, 0, 0.35), offset: Vector::new(1.0, 1.0), blur_radius: 4.0 },
            snap: false,
            ..Default::default()
        });
        let track = container(knob)
            .width(WIDTH)
            .height(HEIGHT)
            .padding(padding::top(PAD).left(PAD + pos * TRAVEL))
            .style(move |_| {
                // Aus = grau, an = Verlauf in den Farben des App-Icons.
                let fill = gradient::Linear::new(Degrees(120.0))
                    .add_stop(0.05, mix(Color::from_rgb8(0x5a, 0x52, 0x4e), RUST, pos))
                    .add_stop(0.95, mix(Color::from_rgb8(0x3d, 0x37, 0x34), ACCENT, pos));
                container::Style {
                    background: Some(fill.into()),
                    border: border::rounded(HEIGHT / 2.0),
                    ..Default::default()
                }
            });
        let (press, release, leave) = (on_event(Event::Press), on_event(Event::Release), on_event(Event::Leave));
        mouse_area(track)
            .on_move(move |p| on_event(Event::Move(p)))
            .on_press(press)
            .on_release(release)
            .on_exit(leave)
            .interaction(mouse::Interaction::Pointer)
            .into()
    }
}

fn target(on: bool) -> f32 {
    if on { 1.0 } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f32) -> Event {
        Event::Move(Point::new(x, 10.0))
    }

    #[test]
    fn click_and_drag() {
        let now = Instant::now();
        let later = now + Duration::from_secs(1);
        let mut s = Slider::new(false);
        // Klick schaltet um, der Knopf gleitet nach rechts.
        s.update(at(10.0), now);
        s.update(Event::Press, now);
        assert_eq!(s.update(Event::Release, now), Some(true));
        assert!(s.is_animating(now));
        assert_eq!(s.position(later), 1.0);
        // Ein kurzes Stück ziehen springt zurück, ohne umzuschalten.
        s.update(at(45.0), later);
        s.update(Event::Press, later);
        s.update(at(38.0), later);
        assert_eq!(s.update(Event::Release, later), None);
        // Über die Mitte ziehen schaltet um, auch beim Verlassen.
        let end = later + Duration::from_secs(1);
        s.update(at(45.0), end);
        s.update(Event::Press, end);
        s.update(at(15.0), end);
        assert_eq!(s.update(Event::Leave, end), Some(false));
        // Bloßes Darüberfahren ändert nichts.
        assert_eq!(s.update(Event::Leave, end), None);
    }
}
