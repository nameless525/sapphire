//! How the canvas draws a frame: the grid, the wires under the nodes, the nodes in the graph's order with the
//! selection over the rest, then whatever's held. Only what reaches the pane adds a shape, and text and ports go
//! when they'd be too small to read or take, so a graph zoomed out to fit costs its nodes' rectangles and its
//! wires' curves.

use egui::epaint::CubicBezierShape;
use egui::{Align2, Color32, CornerRadius, FontId, Painter, Rect, Stroke, StrokeKind, Visuals, pos2, vec2};

use super::{
    Canvas, Drawn, Gesture, Node, NodeGraph, PORT_RADIUS, PORT_ZOOM, PortRef, Side, TITLE_HEIGHT, View,
    curve, node_size, port_point,
};

/// Below this zoom, text would be under about 7 points: titles and port names go.
pub(super) const TEXT_ZOOM: f32 = 0.55;
/// The grid's step, in canvas units, and the least it's drawn apart on screen, in points: zoomed out, the step
/// grows fourfold until it's that far apart.
const GRID: f32 = 32.0;
const GRID_LEAST: f32 = 12.0;
/// The most grid lines a direction, whatever the pane's size.
const GRID_MOST: i32 = 400;

const BACKGROUND: Color32 = Color32::from_gray(24);
const GRID_LINE: Color32 = Color32::from_gray(34);
const BODY: Color32 = Color32::from_rgb(44, 46, 52);
const TITLE_BAR: Color32 = Color32::from_rgb(62, 66, 76);
const OUTLINE: Color32 = Color32::from_gray(84);
const TITLE_TEXT: Color32 = Color32::from_gray(225);
const PORT_TEXT: Color32 = Color32::from_gray(175);
const PORT_EDGE: Color32 = Color32::from_gray(20);
const HOVERED: Color32 = Color32::from_gray(235);
const ACCEPTED: Color32 = Color32::from_rgb(120, 210, 140);
const NOTE: Color32 = Color32::from_gray(210);
/// The editor's colour for a problem.
const REFUSED: Color32 = Color32::from_rgb(255, 130, 115);

pub(super) fn paint<G: NodeGraph + ?Sized>(
    painter: &Painter,
    canvas: &Canvas,
    graph: &G,
    visuals: &Visuals,
) -> Drawn {
    let rect = canvas.rect;
    let view = canvas.view;
    let clip = painter.clip_rect().intersect(rect);
    let mut drawn = Drawn::default();
    painter.rect_filled(rect, 0.0, BACKGROUND);
    grid(painter, view, rect);

    let pulled = match &canvas.gesture {
        Some(Gesture::Wire(held)) => held.pulled.map(|wire| wire.key),
        _ => None,
    };
    let width = wire_width(view.zoom);
    for at in 0..graph.wire_count() {
        let wire = graph.wire(at);
        if Some(wire.key) == pulled {
            continue;
        }
        // Zoomed out past its ports, a wire ends at its node's edge, which is where the port would be.
        let Some(points) = canvas.wire_curve(graph, &wire) else { continue };
        if !Rect::from_points(&points).expand(width).intersects(clip) {
            continue;
        }
        let Some(&from) = canvas.places.get(&wire.from.node) else { continue };
        let look = graph.wire_look(at);
        let stroke = if canvas.wires.iter().any(|selected| selected.key == wire.key) {
            Stroke::new(width + 2.0, visuals.selection.stroke.color)
        } else if let Some(mark) = look.mark {
            Stroke::new(width + 1.0, mark)
        } else {
            Stroke::new(width, type_color(graph.port(from, Side::Output, wire.from.index).ty))
        };
        painter.add(CubicBezierShape::from_points_stroke(points, false, Color32::TRANSPARENT, stroke));
        drawn.wires += 1;
        if !look.note.is_empty() && view.zoom >= TEXT_ZOOM {
            // A little way along, so a state's several wires each show theirs clear of the port.
            let at = super::along(points, 0.18);
            let galley = painter.layout_no_wrap(
                look.note.to_owned(),
                FontId::proportional(text_size(11.0, view.zoom)),
                NOTE,
            );
            let place = Rect::from_center_size(at, galley.size());
            painter.rect_filled(place.expand(2.0), 3.0, Color32::from_black_alpha(200));
            painter.galley(place.min, galley, NOTE);
            drawn.labels += 1;
        }
    }

    for selected in [false, true] {
        if selected && canvas.selection.is_empty() {
            break;
        }
        for place in 0..graph.node_count() {
            let node = graph.node(place);
            if canvas.selection.contains(&node.key) == selected {
                draw_node(painter, canvas, graph, place, &node, selected, visuals, clip, &mut drawn);
            }
        }
    }

    match &canvas.gesture {
        Some(Gesture::Wire(held)) => {
            let Some(fixed) = canvas.port_on_screen(graph, held.fixed) else { return drawn };
            let loose = held
                .over
                .as_ref()
                .and_then(|(port, _)| canvas.port_on_screen(graph, *port))
                .unwrap_or_else(|| view.to_screen(rect, held.end));
            let (start, end) = match held.fixed.side {
                Side::Output => (fixed, loose),
                Side::Input => (loose, fixed),
            };
            let color = match &held.over {
                Some((_, Ok(()))) => ACCEPTED,
                Some((_, Err(_))) => REFUSED,
                None => canvas.places.get(&held.fixed.node).map_or(HOVERED, |&place| {
                    type_color(graph.port(place, held.fixed.side, held.fixed.index).ty)
                }),
            };
            painter.add(CubicBezierShape::from_points_stroke(
                curve(start, end, view.zoom),
                false,
                Color32::TRANSPARENT,
                Stroke::new(width.max(2.0), color),
            ));
            if let Some((_, Err(why))) = &held.over {
                let galley = painter.layout_no_wrap(why.clone(), FontId::proportional(13.0), REFUSED);
                let at = view.to_screen(rect, held.end) + vec2(14.0, 14.0);
                painter.rect_filled(
                    Rect::from_min_size(at, galley.size()).expand(4.0),
                    3.0,
                    Color32::from_black_alpha(220),
                );
                painter.galley(at, galley, REFUSED);
            }
        }
        Some(Gesture::Box { from, to, .. }) => {
            let area = Rect::from_two_pos(view.to_screen(rect, *from), view.to_screen(rect, *to));
            painter.rect(
                area,
                0.0,
                visuals.selection.bg_fill.gamma_multiply(0.25),
                Stroke::new(1.0, visuals.selection.stroke.color),
                StrokeKind::Inside,
            );
        }
        Some(Gesture::Pan | Gesture::Press { .. } | Gesture::Move { .. }) | None => {}
    }
    drawn
}

#[expect(clippy::too_many_arguments, reason = "one node's drawing, called from one place")]
fn draw_node<G: NodeGraph + ?Sized>(
    painter: &Painter,
    canvas: &Canvas,
    graph: &G,
    place: usize,
    node: &Node<'_>,
    selected: bool,
    visuals: &Visuals,
    clip: Rect,
    drawn: &mut Drawn,
) {
    let view = canvas.view;
    let zoom = view.zoom;
    let corner = canvas.drawn_at(node);
    let size = node_size(node.inputs, node.outputs);
    let body =
        Rect::from_min_max(view.to_screen(canvas.rect, corner), view.to_screen(canvas.rect, corner + size));
    if !body.expand(PORT_RADIUS * zoom + 4.0).intersects(clip) {
        return;
    }
    drawn.nodes += 1;
    // Corners under 2 points round nothing a person sees, and a square one tessellates as four points.
    let round = match (6.0 * zoom).round() {
        round if round < 2.0 => 0,
        round => round.min(12.0) as u8,
    };
    if let Some(ring) = node.ring {
        painter.rect_stroke(body.expand(2.0), round, Stroke::new(3.0, ring), StrokeKind::Outside);
    }
    let outline =
        if selected { Stroke::new(2.0, visuals.selection.stroke.color) } else { Stroke::new(1.0, OUTLINE) };
    painter.rect(body, round, BODY, outline, StrokeKind::Inside);
    // The title bar sits inside the outline, so one shape draws the body and its edge.
    let title = Rect::from_min_max(body.min, pos2(body.max.x, body.min.y + TITLE_HEIGHT * zoom))
        .shrink(outline.width);
    let inner = round.saturating_sub(outline.width as u8);
    painter.rect_filled(title, CornerRadius { nw: inner, ne: inner, sw: 0, se: 0 }, TITLE_BAR);

    let words = zoom >= TEXT_ZOOM;
    let inside = words.then(|| painter.with_clip_rect(body.intersect(clip)));
    if let Some(inside) = &inside {
        inside.text(
            title.left_center() + vec2(8.0 * zoom, 0.0),
            Align2::LEFT_CENTER,
            node.title,
            FontId::proportional(text_size(13.0, zoom)),
            TITLE_TEXT,
        );
        drawn.labels += 1;
    }
    if zoom < PORT_ZOOM {
        return;
    }
    let radius = PORT_RADIUS * zoom;
    for (side, count) in [(Side::Input, node.inputs), (Side::Output, node.outputs)] {
        for index in 0..count {
            let port = graph.port(place, side, index);
            let at = view.to_screen(canvas.rect, port_point(corner, side, index));
            // Below the zoom text shows, a port's dark edge is under a point wide: a disc alone is cheaper.
            if words {
                painter.circle(at, radius, type_color(port.ty), Stroke::new(1.0, PORT_EDGE));
            } else {
                painter.circle_filled(at, radius, type_color(port.ty));
            }
            if let Some(ring) = port_ring(canvas, PortRef { node: node.key, side, index }) {
                painter.circle_stroke(at, radius + 2.0, Stroke::new(2.0, ring));
            }
            drawn.ports += 1;
            if let Some(inside) = &inside {
                let (offset, anchor) = match side {
                    Side::Input => (radius + 5.0 * zoom, Align2::LEFT_CENTER),
                    Side::Output => (-(radius + 5.0 * zoom), Align2::RIGHT_CENTER),
                };
                inside.text(
                    at + vec2(offset, 0.0),
                    anchor,
                    port.name,
                    FontId::proportional(text_size(11.5, zoom)),
                    PORT_TEXT,
                );
                drawn.labels += 1;
            }
        }
    }
}

/// The ring round a port: the one under the pointer, the held wire's ends, and the port a held wire is over, in
/// the colour of what the graph says of it.
fn port_ring(canvas: &Canvas, port: PortRef) -> Option<Color32> {
    match &canvas.gesture {
        Some(Gesture::Wire(held)) => match &held.over {
            Some((over, verdict)) if *over == port => Some(if verdict.is_ok() { ACCEPTED } else { REFUSED }),
            _ => (held.fixed == port).then_some(HOVERED),
        },
        _ => (canvas.hovered == Some(port)).then_some(HOVERED),
    }
}

fn wire_width(zoom: f32) -> f32 {
    (2.0 * zoom).clamp(1.0, 3.0)
}

/// A text's size at `zoom`, on whole points, so a zoom lays out and rasterizes a few sizes rather than one a frame.
fn text_size(points: f32, zoom: f32) -> f32 {
    (points * zoom).round().clamp(6.0, 48.0)
}

/// A port's colour, from what it carries: the same type is the same colour in every graph.
fn type_color(ty: &str) -> Color32 {
    // FNV-1a, for a hue that doesn't move between runs or builds.
    let hash = ty.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
    });
    let hue = (hash % 360) as f32 / 360.0;
    egui::ecolor::Hsva::new(hue, 0.5, 0.9, 1.0).into()
}

/// The grid behind the nodes: lines a step apart, the step growing as the canvas zooms out.
fn grid(painter: &Painter, view: View, rect: Rect) {
    let mut step = GRID;
    while step * view.zoom < GRID_LEAST {
        step *= 4.0;
    }
    let first = view.to_canvas(rect, rect.min);
    let last = view.to_canvas(rect, rect.max);
    let stroke = Stroke::new(1.0, GRID_LINE);
    // Counted rather than stepped, so a far-panned canvas, where adding a step to a coordinate can leave it as
    // it was, still ends.
    let lines = |from: f32, to: f32| {
        let start = (from / step).ceil();
        let count = (((to / step).floor() - start) as i32).clamp(-1, GRID_MOST);
        (0..=count).map(move |line| (start + line as f32) * step)
    };
    for x in lines(first.x, last.x) {
        let x = view.to_screen(rect, pos2(x, 0.0)).x;
        painter.line_segment([pos2(x, rect.top()), pos2(x, rect.bottom())], stroke);
    }
    for y in lines(first.y, last.y) {
        let y = view.to_screen(rect, pos2(0.0, y)).y;
        painter.line_segment([pos2(rect.left(), y), pos2(rect.right(), y)], stroke);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_type_has_one_colour_and_text_comes_in_whole_sizes() {
        assert_eq!(type_color("pose"), type_color("pose"));
        assert_ne!(type_color("pose"), type_color("float"));
        assert_eq!(text_size(13.0, 0.97), 13.0);
        assert_eq!(text_size(13.0, 0.1), 6.0);
        assert_eq!(text_size(13.0, 40.0), 48.0);
    }
}
