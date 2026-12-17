//! Integer geometry in logical pixels.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

impl Point {
    pub const fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct Size {
    pub w: i32,
    pub h: i32,
}

impl Size {
    pub const fn new(w: i32, h: i32) -> Self {
        Self { w, h }
    }
}

/// Distances from each edge of a rectangle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct Insets {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Insets {
    pub const ZERO: Self = Self::uniform(0);

    pub const fn uniform(value: i32) -> Self {
        Self {
            left: value,
            top: value,
            right: value,
            bottom: value,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }

    pub const fn from_size(size: Size) -> Self {
        Self::new(0, 0, size.w, size.h)
    }

    pub const fn origin(self) -> Point {
        Point::new(self.x, self.y)
    }

    pub const fn size(self) -> Size {
        Size::new(self.w, self.h)
    }

    /// First column past the right edge.
    pub const fn right(self) -> i32 {
        self.x.saturating_add(self.w)
    }

    /// First row past the bottom edge.
    pub const fn bottom(self) -> i32 {
        self.y.saturating_add(self.h)
    }

    pub const fn is_empty(self) -> bool {
        self.w <= 0 || self.h <= 0
    }

    /// Whether `point` is inside; the right and bottom edges are excluded.
    pub const fn contains(self, point: Point) -> bool {
        point.x >= self.x && point.x < self.right() && point.y >= self.y && point.y < self.bottom()
    }

    /// The same rectangle, moved by `offset`.
    pub const fn translated(self, offset: Point) -> Self {
        Self::new(
            self.x.saturating_add(offset.x),
            self.y.saturating_add(offset.y),
            self.w,
            self.h,
        )
    }

    /// Shrinks the rectangle by `insets`; the size never goes below zero.
    pub fn inset(self, insets: Insets) -> Self {
        Self {
            x: self.x + insets.left,
            y: self.y + insets.top,
            w: (self.w - insets.left - insets.right).max(0),
            h: (self.h - insets.top - insets.bottom).max(0),
        }
    }

    /// Splits into a top part `first` pixels high and a bottom part, separated
    /// by `gap`.
    pub fn split_rows(self, first: i32, gap: i32) -> (Self, Self) {
        let first = first.clamp(0, (self.h - gap).max(0));
        let second = (self.h - gap - first).max(0);
        (
            Self::new(self.x, self.y, self.w, first),
            Self::new(self.x, self.bottom() - second, self.w, second),
        )
    }

    /// A rectangle of `size` centered in `within`.
    pub fn centered(size: Size, within: Self) -> Self {
        Self::new(
            within.x + (within.w - size.w) / 2,
            within.y + (within.h - size.h) / 2,
            size.w,
            size.h,
        )
    }

    /// Shrinks then moves the rectangle so that it lies entirely in `bounds`.
    pub fn clamped_to(self, bounds: Self) -> Self {
        let max_w = bounds.w.max(0);
        let max_h = bounds.h.max(0);
        let w = self.w.clamp(0, max_w);
        let h = self.h.clamp(0, max_h);
        let max_x = bounds.x.saturating_add(max_w - w);
        let max_y = bounds.y.saturating_add(max_h - h);
        Self {
            x: self.x.clamp(bounds.x, max_x),
            y: self.y.clamp(bounds.y, max_y),
            w,
            h,
        }
    }

    /// Whether two rectangles overlap.
    pub const fn intersects(self, other: Self) -> bool {
        self.x < other.right()
            && self.right() > other.x
            && self.y < other.bottom()
            && self.bottom() > other.y
    }

    /// The rectangle covered by both, if they overlap.
    pub fn intersection(self, other: Self) -> Option<Self> {
        let x = self.x.max(other.x);
        let y = self.y.max(other.y);
        let right = self.right().min(other.right());
        let bottom = self.bottom().min(other.bottom());
        if right > x && bottom > y {
            Some(Self::new(x, y, right - x, bottom - y))
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contains_excludes_the_right_and_bottom_edges() {
        let rect = Rect::new(10, 20, 100, 50);

        assert!(rect.contains(Point::new(10, 20)));
        assert!(rect.contains(Point::new(109, 69)));
        assert!(!rect.contains(Point::new(110, 69)));
        assert!(!rect.contains(Point::new(109, 70)));
        assert!(!rect.contains(Point::new(9, 20)));
    }

    #[test]
    fn translating_moves_the_origin_and_keeps_the_size() {
        let rect = Rect::new(8, 46, 948, 1026).translated(Point::new(1920, -10));

        assert_eq!(rect, Rect::new(1928, 36, 948, 1026));
    }

    #[test]
    fn inset_shrinks_each_side() {
        let rect = Rect::new(0, 0, 1920, 1080).inset(Insets {
            left: 52,
            top: 1,
            right: 2,
            bottom: 3,
        });

        assert_eq!(rect, Rect::new(52, 1, 1866, 1076));
    }

    #[test]
    fn inset_never_yields_a_negative_size() {
        let rect = Rect::new(0, 0, 10, 10).inset(Insets::uniform(8));

        assert_eq!(rect.size(), Size::new(0, 0));
    }

    #[test]
    fn split_rows_loses_no_pixel() {
        let (top, bottom) = Rect::new(8, 8, 1904, 1064).split_rows(528, 8);

        assert_eq!(top, Rect::new(8, 8, 1904, 528));
        assert_eq!(bottom, Rect::new(8, 544, 1904, 528));
    }

    #[test]
    fn centered_places_the_size_in_the_middle() {
        let rect = Rect::centered(Size::new(800, 600), Rect::new(52, 0, 1868, 1080));

        assert_eq!(rect, Rect::new(586, 240, 800, 600));
    }

    #[test]
    fn clamped_to_moves_a_rect_that_sticks_out() {
        let bounds = Rect::new(0, 0, 1920, 1080);

        assert_eq!(
            Rect::new(1800, -40, 400, 300).clamped_to(bounds),
            Rect::new(1520, 0, 400, 300)
        );
    }

    #[test]
    fn clamped_to_shrinks_a_rect_larger_than_the_bounds() {
        let bounds = Rect::new(10, 10, 500, 400);

        assert_eq!(Rect::new(0, 0, 900, 900).clamped_to(bounds), bounds);
    }

    #[test]
    fn rect_intersection_and_intersects() {
        let a = Rect::new(0, 0, 100, 100);
        let b = Rect::new(50, 50, 100, 100);
        let c = Rect::new(200, 200, 50, 50);

        assert!(a.intersects(b));
        assert!(b.intersects(a));
        assert!(!a.intersects(c));
        assert_eq!(a.intersection(b), Some(Rect::new(50, 50, 50, 50)));
        assert_eq!(a.intersection(c), None);
    }

    #[test]
    fn clamped_to_never_overflows_or_panics_on_extreme_coords() {
        let bounds = Rect::new(i32::MAX - 10, i32::MAX - 5, 100, 100);
        let clamped = Rect::new(i32::MIN, i32::MAX, -200, 50).clamped_to(bounds);
        assert!(clamped.x >= bounds.x);
        assert!(clamped.y >= bounds.y);
        assert_eq!(clamped.w, 0);
        assert_eq!(clamped.h, 50);

        let neg_bounds = Rect::new(10, 20, -50, -10);
        assert_eq!(
            Rect::new(0, 0, 100, 100).clamped_to(neg_bounds),
            Rect::new(10, 20, 0, 0)
        );
    }
}
