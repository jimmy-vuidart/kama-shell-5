//! The pointer and the icon dragged under it.

use super::*;

/// How far from a view the pointer may be and still show on it: more than
/// any pointer image is large.
pub(super) const CURSOR_REACH: i32 = 256;

/// What is drawn at the pointer.
pub enum Cursor {
    /// A surface provided by the client under the pointer.
    Surface {
        surface: WlSurface,
        location: Point<i32, Logical>,
    },
    /// An image from the cursor theme, of `pixels` drawn over `size`.
    Image {
        buffer: MemoryRenderBuffer,
        location: Point<f64, Logical>,
        pixels: Size<i32, Logical>,
        size: Size<i32, Logical>,
    },
}

impl Cursor {
    /// Where the pointer image starts, in the global space.
    pub(super) fn point(&self) -> ModelPoint {
        match self {
            Cursor::Surface { location, .. } => ModelPoint::new(location.x, location.y),
            Cursor::Image { location, .. } => {
                ModelPoint::new(location.x.floor() as i32, location.y.floor() as i32)
            }
        }
    }
}

/// The pointer image, `to_view` moving it from the global space to the view.
pub(super) fn push_cursor(
    elements: &mut Vec<SceneElement>,
    renderer: &mut GlesRenderer,
    cursor: Option<Cursor>,
    to_view: Point<i32, Logical>,
    scale: f64,
) {
    match cursor {
        Some(Cursor::Surface { surface, location }) => {
            elements.extend(render_elements_from_surface_tree::<_, SceneElement>(
                renderer,
                &surface,
                physical(location + to_view, scale),
                scale,
                1.0,
                Kind::Cursor,
            ));
        }
        Some(Cursor::Image {
            buffer,
            location,
            pixels,
            size,
        }) => {
            let location = (location + to_view.to_f64()).to_physical(scale);
            match image(
                renderer,
                &buffer,
                location,
                pixels,
                size,
                Kind::Cursor,
                None,
            ) {
                Ok(element) => elements.push(SceneElement::Texture(element)),
                Err(error) => warn!(?error, "cannot upload the cursor"),
            }
        }
        None => {}
    }
}

/// Floating drag-and-drop badge or client icon, rendered with `Kind::Unspecified`
/// so it is never clipped to the hardware cursor plane size.
pub(super) fn push_dnd_icon(
    elements: &mut Vec<SceneElement>,
    renderer: &mut GlesRenderer,
    dnd_icon: Option<Cursor>,
    to_view: Point<i32, Logical>,
    scale: f64,
) {
    match dnd_icon {
        Some(Cursor::Surface { surface, location }) => {
            elements.extend(render_elements_from_surface_tree::<_, SceneElement>(
                renderer,
                &surface,
                physical(location + to_view, scale),
                scale,
                1.0,
                Kind::Unspecified,
            ));
        }
        Some(Cursor::Image {
            buffer,
            location,
            pixels,
            size,
        }) => {
            let location = (location + to_view.to_f64()).to_physical(scale);
            match image(
                renderer,
                &buffer,
                location,
                pixels,
                size,
                Kind::Unspecified,
                None,
            ) {
                Ok(element) => elements.push(SceneElement::Texture(element)),
                Err(error) => warn!(?error, "cannot upload the drag-and-drop badge"),
            }
        }
        None => {}
    }
}
