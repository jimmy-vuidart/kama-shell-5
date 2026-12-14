//! The specular shine of a metallic theme (`docs/nouveau_design/`, § 3):
//! a lit edge along the top of panels, sections and buttons, a diagonal
//! sheen across buttons, and the light band of active ones' gold. At rest the
//! light sits at 24 % from the left; under the pointer it glides after it,
//! smoothed, and glides back when the pointer leaves.
//!
//! Wraps what it lights without changing its layout. The light is drawn
//! after the content, in the same layer: iced draws the quads of a layer
//! before its text and images, so it lies over the backgrounds and under
//! the words and icons, as the design wants. Without metal (light and dark
//! themes), it draws nothing.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, mouse, overlay, renderer};
use iced::gradient::Linear;
use iced::{
    Background, Border, Color, Element, Event, Gradient, Length, Radians, Rectangle, Renderer,
    Size, Theme, Vector, window,
};

use crate::style::{Metal, Palette};

use coquille_theme::shine as light;

/// Where the light rests, in percent of the width from the left.
pub const REST: f32 = light::REST * 100.0;

static MOTION: AtomicBool = AtomicBool::new(true);

/// Whether the light follows the pointer (`[animations] enabled`). Off, it
/// stays at rest.
pub fn set_motion(enabled: bool) {
    MOTION.store(enabled, Ordering::Relaxed);
}

fn motion() -> bool {
    MOTION.load(Ordering::Relaxed)
}

/// What is lit, and how.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A large panel: a 2 px lit edge, ±22 %.
    Panel,
    /// A row or card inside a panel: a 2 px edge, ±24 %, a little dimmer.
    Section,
    /// A button or tile at rest: a 1.5 px edge, ±26 %, and a diagonal sheen.
    Button,
    /// A chosen or active element on polished gold: its light band moves.
    Active,
}

/// `content` lit as a panel.
pub fn panel<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    palette: Palette,
    radius: f32,
) -> Shine<'a, Message> {
    Shine::new(content, Kind::Panel, palette, radius)
}

/// `content` lit as a section of a panel.
pub fn section<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    palette: Palette,
    radius: f32,
) -> Shine<'a, Message> {
    Shine::new(content, Kind::Section, palette, radius)
}

/// `content` lit as a button, active or not.
pub fn button<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    palette: Palette,
    radius: f32,
    active: bool,
) -> Shine<'a, Message> {
    let kind = if active { Kind::Active } else { Kind::Button };
    Shine::new(content, kind, palette, radius)
}

pub struct Shine<'a, Message> {
    content: Element<'a, Message>,
    kind: Kind,
    metal: Option<Metal>,
    radius: f32,
}

impl<'a, Message: 'a> Shine<'a, Message> {
    pub fn new(
        content: impl Into<Element<'a, Message>>,
        kind: Kind,
        palette: Palette,
        radius: f32,
    ) -> Self {
        Self {
            content: content.into(),
            kind,
            metal: palette.metal,
            radius,
        }
    }
}

impl<'a, Message: 'a> From<Shine<'a, Message>> for Element<'a, Message> {
    fn from(shine: Shine<'a, Message>) -> Self {
        Element::new(shine)
    }
}

/// Where the light is (a fraction of the width), and where it goes.
type State = light::Light<Instant>;

/// Where the light goes, in percent: under the pointer when it is over
/// `bounds` (horizontally clamped), at rest otherwise.
fn target(pointer: Option<(f32, f32)>, bounds: Rectangle) -> f32 {
    let over = |x: f32, y: f32| bounds.contains(iced::Point::new(x, y));
    let (x, over) = pointer.map_or((0.0, false), |(x, y)| (x, over(x, y)));
    light::target(x, bounds.x, bounds.width, over) * 100.0
}

/// The stops of a CSS-like gradient given in percent (which may lie outside
/// `0..=100` and go backwards), as iced takes them: offsets in `0..=1`,
/// strictly increasing, at most 8. A stop before a previous one moves to it
/// (as in CSS); what lies outside is cut, with the color at the cut
/// interpolated; before the first and after the last, their colors go on.
pub fn stops(given: &[(f32, Color)]) -> Vec<(f32, Color)> {
    let mut stops: Vec<(f32, Color)> = Vec::with_capacity(given.len() + 2);
    let mut highest = f32::NEG_INFINITY;
    for &(position, color) in given {
        highest = highest.max(position);
        stops.push((highest, color));
    }
    let Some(&(first_at, first)) = stops.first() else {
        return Vec::new();
    };
    let &(last_at, last) = stops.last().unwrap_or(&(first_at, first));
    let color_at = |at: f32| -> Color {
        if at <= first_at {
            return first;
        }
        if at >= last_at {
            return last;
        }
        for pair in stops.windows(2) {
            let ((a, ca), (b, cb)) = (pair[0], pair[1]);
            if at >= a && at <= b {
                let t = if b > a { (at - a) / (b - a) } else { 1.0 };
                return lerp(ca, cb, t);
            }
        }
        last
    };
    let mut out = vec![(0.0, color_at(0.0))];
    out.extend(
        stops
            .iter()
            .filter(|(at, _)| *at > 0.0 && *at < 100.0)
            .map(|&(at, color)| (at / 100.0, color)),
    );
    out.push((1.0, color_at(100.0)));
    // Strictly increasing: a hard edge becomes a very short ramp.
    for index in 1..out.len() {
        let floor = out[index - 1].0 + 1e-4;
        if out[index].0 < floor {
            out[index].0 = floor.min(1.0);
        }
    }
    out.dedup_by(|later, earlier| later.0 <= earlier.0);
    out.truncate(8);
    out
}

fn lerp(a: Color, b: Color, t: f32) -> Color {
    let mix = |x: f32, y: f32| x + (y - x) * t;
    Color {
        r: mix(a.r, b.r),
        g: mix(a.g, b.g),
        b: mix(a.b, b.b),
        a: mix(a.a, b.a),
    }
}

/// `color`, fully clear: what CSS calls `transparent` next to it, without
/// darkening the ramp toward black.
fn clear(color: Color) -> Color {
    Color { a: 0.0, ..color }
}

fn faded(color: Color, opacity: f32) -> Color {
    Color {
        a: color.a * opacity,
        ..color
    }
}

/// The lit edge: dim at both ends, bright around the light.
fn edge(metal: Metal, x: f32, spread: f32, opacity: f32) -> Vec<(f32, Color)> {
    stops(&[
        (0.0, faded(metal.border_dim, opacity)),
        (x - spread, faded(metal.border_mid, opacity)),
        (x, faded(metal.shine_peak, opacity)),
        (x + spread, faded(metal.border_mid, opacity)),
        (100.0, faded(metal.border_dim, opacity)),
    ])
}

/// The diagonal sheen of a button at rest.
fn sheen(metal: Metal, x: f32) -> Vec<(f32, Color)> {
    let (edge, core) = (metal.btn_shine_edge, metal.btn_shine_core);
    stops(&[
        (x - 28.0, clear(edge)),
        (x - 14.0, edge),
        (x, core),
        (x + 14.0, edge),
        (x + 28.0, clear(edge)),
    ])
}

/// The polished gold of an active element, its light band moved to `x`:
/// the whole gradient slides, so there is only one highlight.
fn beam(metal: Metal, x: f32) -> Vec<(f32, Color)> {
    let [.., peak, _, _] = coquille_theme::Metal::ACTIVE_STOPS;
    let shift = x - peak * 100.0;
    let given: Vec<(f32, Color)> = coquille_theme::Metal::ACTIVE_STOPS
        .into_iter()
        .zip(metal.active_base)
        .map(|(at, color)| (at * 100.0 + shift, color))
        .collect();
    stops(&given)
}

fn gradient(degrees: f32, stops: &[(f32, Color)]) -> Background {
    let linear = stops.iter().fold(
        Linear::new(Radians(degrees.to_radians())),
        |linear, &(offset, color)| linear.add_stop(offset, color),
    );
    Background::Gradient(Gradient::Linear(linear))
}

impl<Message> Shine<'_, Message> {
    fn paint(&self, renderer: &mut Renderer, bounds: Rectangle, x: f32) {
        use iced::advanced::Renderer as _;

        let Some(metal) = self.metal else {
            return;
        };
        let rounded = |bounds: Rectangle| renderer::Quad {
            bounds,
            border: Border {
                radius: self.radius.into(),
                ..Border::default()
            },
            ..renderer::Quad::default()
        };
        // The edge runs between the corners: iced does not cut a child to a
        // rounded parent, and the ends are dim anyway.
        let along_top = |height: f32| {
            let inset = self.radius.min(bounds.width / 4.0);
            renderer::Quad {
                bounds: Rectangle {
                    x: bounds.x + inset,
                    y: bounds.y,
                    width: (bounds.width - 2.0 * inset).max(0.0),
                    height,
                },
                ..renderer::Quad::default()
            }
        };
        match self.kind {
            Kind::Panel => {
                renderer.fill_quad(along_top(2.0), gradient(90.0, &edge(metal, x, 22.0, 1.0)));
            }
            Kind::Section => {
                renderer.fill_quad(along_top(2.0), gradient(90.0, &edge(metal, x, 24.0, 0.92)));
            }
            Kind::Button => {
                renderer.fill_quad(rounded(bounds), gradient(108.0, &sheen(metal, x)));
                renderer.fill_quad(along_top(1.5), gradient(90.0, &edge(metal, x, 26.0, 0.85)));
            }
            Kind::Active => {
                renderer.fill_quad(rounded(bounds), gradient(135.0, &beam(metal, x)));
            }
        }
    }
}

impl<Message> Widget<Message, Theme, Renderer> for Shine<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.content.as_widget().size_hint()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
        let bounds = layout.bounds();
        if bounds.width > 0.0 && bounds.height > 0.0 {
            let state = tree.state.downcast_ref::<State>();
            self.paint(renderer, bounds, state.current * 100.0);
        }
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
        if self.metal.is_none() {
            return;
        }
        let state = tree.state.downcast_mut::<State>();
        let bounds = layout.bounds();
        match event {
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                let pointer = cursor.position().map(|point| (point.x, point.y));
                state.target = if motion() {
                    target(pointer, bounds) / 100.0
                } else {
                    light::REST
                };
            }
            Event::Mouse(mouse::Event::CursorLeft) | Event::Window(window::Event::Unfocused) => {
                state.target = light::REST;
            }
            Event::Window(window::Event::RedrawRequested(now)) => {
                if state.current == state.target {
                    state.last = None;
                    return;
                }
                let elapsed = state
                    .last
                    .map_or(1.0 / 60.0, |last| now.duration_since(last).as_secs_f32())
                    .min(0.1);
                state.current = if motion() {
                    light::step(state.current, state.target, elapsed)
                } else {
                    state.target
                };
                state.last = Some(*now);
            }
            _ => {}
        }
        if state.current != state.target {
            shell.request_redraw();
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOX: Rectangle = Rectangle {
        x: 100.0,
        y: 50.0,
        width: 200.0,
        height: 40.0,
    };

    #[test]
    fn the_light_follows_the_pointer_over_it_and_rests_elsewhere() {
        assert_eq!(target(Some((200.0, 60.0)), BOX), 50.0);
        // Never quite to the ends.
        assert_eq!(target(Some((101.0, 60.0)), BOX), 4.0);
        assert_eq!(target(Some((299.0, 60.0)), BOX), 96.0);
        assert_eq!(target(Some((200.0, 10.0)), BOX), REST);
        assert_eq!(target(None, BOX), REST);
    }

    fn white(a: f32) -> Color {
        Color { a, ..Color::WHITE }
    }

    #[test]
    fn stops_inside_are_kept_in_order() {
        let given = [(0.0, white(0.1)), (50.0, white(1.0)), (100.0, white(0.1))];
        let out = stops(&given);
        assert_eq!(out.len(), 3);
        assert_eq!(out[1], (0.5, white(1.0)));
    }

    #[test]
    fn stops_outside_are_cut_at_their_color() {
        // A beam centred on 0 %: half of it shows.
        let out = stops(&[(-26.0, white(0.0)), (0.0, white(1.0)), (26.0, white(0.0))]);
        assert_eq!(out.first().map(|stop| stop.1), Some(white(1.0)));
        assert_eq!(out.last().map(|stop| stop.1), Some(white(0.0)));

        // A sheen far to the right: it starts clear at the left edge.
        let out = stops(&[(70.0, white(0.0)), (90.0, white(1.0)), (110.0, white(0.0))]);
        assert_eq!(out[0], (0.0, white(0.0)));
        let end = out.last().unwrap();
        assert_eq!(end.0, 1.0);
        assert!((end.1.a - 0.5).abs() < 1e-4);
    }

    #[test]
    fn stops_going_backwards_move_up_as_in_css() {
        // The edge with the light at 4 %: its bright part starts at once.
        let out = stops(&[
            (0.0, white(0.1)),
            (-18.0, white(0.5)),
            (4.0, white(1.0)),
            (26.0, white(0.5)),
            (100.0, white(0.1)),
        ]);
        assert!(out.windows(2).all(|pair| pair[0].0 < pair[1].0));
        assert!(out.iter().all(|(at, _)| (0.0..=1.0).contains(at)));
        assert!(out.len() <= 8);
        assert_eq!(out[1].1, white(1.0));
    }

    #[test]
    fn the_edge_stays_within_what_iced_takes() {
        let metal = Metal::from(coquille_theme::Metal::GOLD);
        for x in [4.0, REST, 50.0, 96.0] {
            for out in [edge(metal, x, 22.0, 1.0), sheen(metal, x), beam(metal, x)] {
                assert!(out.len() <= 8, "{x}");
                assert!(out.windows(2).all(|pair| pair[0].0 < pair[1].0), "{x}");
                assert!(out.iter().all(|(at, _)| (0.0..=1.0).contains(at)), "{x}");
            }
        }
    }
}
