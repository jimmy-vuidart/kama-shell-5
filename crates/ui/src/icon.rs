//! Icons read from files (SVG or raster), as the dock and the file manager
//! draw them: SVG at any size, pictures fitted in their square.

use std::path::Path;

use iced::widget::{image, svg};
use iced::{ContentFit, Element};

/// The image of an icon, ready to be drawn (its handle keeps the decoded
/// picture cached by iced).
#[derive(Debug, Clone)]
pub enum Icon {
    Vector(svg::Handle),
    Raster(image::Handle),
}

impl Icon {
    /// The icon in the file at `path`: SVG when its extension says so
    /// (whatever its case), a picture otherwise.
    pub fn from_path(path: &Path) -> Self {
        if is_svg(path) {
            Self::Vector(svg::Handle::from_path(path))
        } else {
            Self::Raster(image::Handle::from_path(path))
        }
    }

    /// The icon drawn in a `size` square, at `opacity`.
    pub fn view<'a, Message: 'a>(&self, size: f32, opacity: f32) -> Element<'a, Message> {
        match self {
            Self::Vector(handle) => svg(handle.clone())
                .width(size)
                .height(size)
                .opacity(opacity)
                .into(),
            Self::Raster(handle) => image(handle.clone())
                .width(size)
                .height(size)
                .content_fit(ContentFit::Contain)
                .opacity(opacity)
                .into(),
        }
    }
}

/// The icon in the file at `path`, drawn in a `size` square.
pub fn from_path<'a, Message: 'a>(path: &Path, size: f32) -> Element<'a, Message> {
    Icon::from_path(path).view(size, 1.0)
}

/// Whether `path` names an SVG file (`.svg`, `.SVG`).
pub fn is_svg(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("svg"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn svg_is_told_by_its_extension_whatever_its_case() {
        assert!(is_svg(Path::new("/icons/firefox.svg")));
        assert!(is_svg(Path::new("/icons/LOGO.SVG")));
        assert!(!is_svg(Path::new("/icons/firefox.png")));
        assert!(!is_svg(Path::new("/icons/svg")));
        assert!(matches!(
            Icon::from_path(Path::new("a.Svg")),
            Icon::Vector(_)
        ));
        assert!(matches!(
            Icon::from_path(Path::new("a.png")),
            Icon::Raster(_)
        ));
    }
}
