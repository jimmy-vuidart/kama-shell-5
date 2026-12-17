//! A client surface drawn through the rounded-corner clip: live, or what it
//! last showed once its client is gone.

use std::collections::HashMap;

use smithay::backend::renderer::{
    Frame,
    element::{
        Element, Id, Kind, RenderElement, UnderlyingStorage, surface::WaylandSurfaceRenderElement,
    },
    gles::{GlesError, GlesFrame, GlesRenderer, GlesTexProgram, Uniform},
    utils::{CommitCounter, DamageSet, OpaqueRegions},
};
use smithay::utils::{
    Buffer as BufferCoords, Physical, Rectangle, Scale, Transform, user_data::UserDataMap,
};

use super::clip::frag_to_local;

/// The parts of `clip` (relative to the element) where the rounded-corner
/// clip lets every pixel through: three bands that do not overlap, leaving
/// out each corner's square and a pixel along every edge, which the clip
/// smooths.
pub fn inscribed<K>(clip: Rectangle<i32, K>, radii: [f32; 4]) -> Vec<Rectangle<i32, K>> {
    let r = |radius: f32| (radius.max(0.0).ceil() as i32).max(1);
    let [top_left, top_right, bottom_right, bottom_left] = radii.map(r);
    let (x, y, w, h) = (clip.loc.x, clip.loc.y, clip.size.w, clip.size.h);
    let top = top_left.max(top_right);
    let bottom = bottom_left.max(bottom_right);
    let band = |x: i32, y: i32, w: i32, h: i32| {
        (w > 0 && h > 0).then(|| Rectangle::<i32, K>::new((x, y).into(), (w, h).into()))
    };
    [
        // Between the corners, from edge to edge.
        band(x + 1, y + top, w - 2, h - top - bottom),
        // Above it, between the two top corners.
        band(x + top_left, y + 1, w - top_left - top_right, top - 1),
        // Below it, between the two bottom corners.
        band(
            x + bottom_left,
            y + h - bottom,
            w - bottom_left - bottom_right,
            bottom - 1,
        ),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// Whether a surface element drawn at `geometry` needs the clip at all:
/// rounded corners, or something outside `clip`.
pub fn needs_clip(
    geometry: Rectangle<i32, Physical>,
    clip: Rectangle<i32, Physical>,
    radii: [f32; 4],
) -> bool {
    radii.iter().any(|radius| *radius > 0.0) || !clip.contains_rect(geometry)
}

/// Tracks stable element [`Id`]s for clipped surfaces so Smithay re-damages a
/// surface whenever its clip rectangle or corner radii change without a new
/// client commit (or when toggling between unclipped and clipped).
#[derive(Debug, Default)]
pub struct ClipCache {
    key: Option<(Rectangle<i32, Physical>, [u32; 4])>,
    ids: HashMap<Id, Id>,
}

impl ClipCache {
    /// Returns a stable `Id` for `inner` under `(clip, radii)`, allocating a
    /// fresh one whenever the clip parameters change.
    pub fn id_for(&mut self, inner: &Id, clip: Rectangle<i32, Physical>, radii: [f32; 4]) -> Id {
        let key = (clip, radii.map(f32::to_bits));
        if self.key != Some(key) {
            self.ids.clear();
            self.key = Some(key);
        }
        if self.ids.len() >= 128 && !self.ids.contains_key(inner) {
            self.ids.clear();
        }
        self.ids
            .entry(inner.clone())
            .or_insert_with(Id::new)
            .clone()
    }
}

/// Wraps a surface element so that nothing shows outside `clip`, whose
/// corners are rounded by `radii` (top-left, top-right, bottom-right,
/// bottom-left). The inner element must draw through the renderer's texture
/// program, which the clip replaces for it.
#[derive(Debug)]
pub struct ClippedSurface<E = WaylandSurfaceRenderElement<GlesRenderer>> {
    id: Id,
    inner: E,
    program: GlesTexProgram,
    clip: Rectangle<i32, Physical>,
    radii: [f32; 4],
}

impl<E> ClippedSurface<E> {
    pub fn new(
        id: Id,
        inner: E,
        program: GlesTexProgram,
        clip: Rectangle<i32, Physical>,
        radii: [f32; 4],
    ) -> Self {
        Self {
            id,
            inner,
            program,
            clip,
            radii,
        }
    }
}

impl<E: Element> Element for ClippedSurface<E> {
    fn id(&self) -> &Id {
        &self.id
    }

    fn current_commit(&self) -> CommitCounter {
        self.inner.current_commit()
    }

    fn src(&self) -> Rectangle<f64, BufferCoords> {
        self.inner.src()
    }

    fn transform(&self) -> Transform {
        self.inner.transform()
    }

    fn geometry(&self, scale: Scale<f64>) -> Rectangle<i32, Physical> {
        self.inner.geometry(scale)
    }

    fn damage_since(
        &self,
        scale: Scale<f64>,
        commit: Option<CommitCounter>,
    ) -> DamageSet<i32, Physical> {
        self.inner.damage_since(scale, commit)
    }

    /// What the client says is opaque, minus what the clip makes
    /// see-through: the rounded corners and the edge pixels. What lies under
    /// the rest is not drawn, and the rest is drawn without blending.
    fn opaque_regions(&self, scale: Scale<f64>) -> OpaqueRegions<i32, Physical> {
        let inner = self.inner.opaque_regions(scale);
        if inner.is_empty() {
            return inner;
        }
        // Both are relative to the element.
        let origin = self.inner.geometry(scale).loc;
        let clip = Rectangle::new(self.clip.loc - origin, self.clip.size);
        let inscribed = inscribed(clip, self.radii);
        inner
            .iter()
            .flat_map(|region| {
                inscribed
                    .iter()
                    .filter_map(move |band| region.intersection(*band))
            })
            .collect()
    }

    fn alpha(&self) -> f32 {
        self.inner.alpha()
    }

    fn kind(&self) -> Kind {
        self.inner.kind()
    }
}

impl<E: RenderElement<GlesRenderer>> RenderElement<GlesRenderer> for ClippedSurface<E> {
    fn draw(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        src: Rectangle<f64, BufferCoords>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        opaque_regions: &[Rectangle<i32, Physical>],
        cache: Option<&UserDataMap>,
    ) -> Result<(), GlesError> {
        let viewport = frame.output_size();
        let (row_x, row_y) = frag_to_local(
            frame.projection(),
            [viewport.w as f32, viewport.h as f32],
            [self.clip.loc.x as f32, self.clip.loc.y as f32],
        );
        let size = [self.clip.size.w as f32, self.clip.size.h as f32];

        frame.override_default_tex_program(
            self.program.clone(),
            vec![
                Uniform::new("clip_row_x", row_x),
                Uniform::new("clip_row_y", row_y),
                Uniform::new("clip_size", size),
                Uniform::new("clip_radius", self.radii),
            ],
        );
        // Only where the clip lets everything through (see
        // `opaque_regions`) is blending turned off: corners and edges blend.
        let result = self
            .inner
            .draw(frame, src, dst, damage, opaque_regions, cache);
        frame.clear_tex_program_override();
        result
    }

    /// Never scanned out directly: the clip only exists in the shader.
    fn underlying_storage(&self, _renderer: &mut GlesRenderer) -> Option<UnderlyingStorage<'_>> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: i32, y: i32, w: i32, h: i32) -> Rectangle<i32, Physical> {
        Rectangle::new((x, y).into(), (w, h).into())
    }

    fn area(rects: &[Rectangle<i32, Physical>]) -> i32 {
        rects.iter().map(|r| r.size.w * r.size.h).sum()
    }

    #[test]
    fn rounded_corners_and_edges_stay_out_of_the_opaque_bands() {
        let clip = rect(0, 0, 100, 80);
        let bands = inscribed(clip, [0.0, 0.0, 12.0, 12.0]);
        // No overlap: the bands add up to what they cover.
        for (i, a) in bands.iter().enumerate() {
            for b in &bands[i + 1..] {
                assert!(!a.overlaps(*b), "{a:?} overlaps {b:?}");
            }
        }
        for band in &bands {
            assert!(clip.contains_rect(*band));
            // Not a pixel along the edges.
            assert!(band.loc.x >= 1 && band.loc.y >= 1);
            assert!(band.loc.x + band.size.w <= 99 && band.loc.y + band.size.h <= 79);
            // Nothing in the bottom corners' squares.
            for corner in [rect(0, 68, 12, 12), rect(88, 68, 12, 12)] {
                assert!(!band.overlaps(corner), "{band:?} is in {corner:?}");
            }
        }
        // Everything else is in: the inner area less the two corners.
        assert_eq!(area(&bands), 98 * 78 - 2 * (11 * 11));
    }

    #[test]
    fn a_square_clip_only_leaves_its_edges() {
        let bands = inscribed(rect(10, 20, 50, 40), [0.0; 4]);
        assert_eq!(area(&bands), 48 * 38);
    }

    #[test]
    fn a_tiny_clip_has_no_opaque_band() {
        assert!(inscribed(rect(0, 0, 20, 20), [12.0; 4]).is_empty());
    }

    #[test]
    fn square_corners_inside_the_clip_need_no_clip() {
        let clip = rect(0, 0, 100, 80);
        assert!(!needs_clip(rect(0, 0, 100, 80), clip, [0.0; 4]));
        assert!(needs_clip(
            rect(0, 0, 100, 80),
            clip,
            [0.0, 0.0, 12.0, 12.0]
        ));
        // A client drawing past its area (shadows) is cut by the clip.
        assert!(needs_clip(rect(-10, -10, 120, 100), clip, [0.0; 4]));
    }

    #[test]
    fn clip_cache_changes_id_only_when_clip_or_radii_change() {
        let mut cache = ClipCache::default();
        let inner = Id::new();
        let clip = rect(0, 0, 100, 80);
        let first = cache.id_for(&inner, clip, [0.0, 0.0, 12.0, 12.0]);
        assert_ne!(first, inner);
        assert_eq!(cache.id_for(&inner, clip, [0.0, 0.0, 12.0, 12.0]), first);
        let resized = cache.id_for(&inner, rect(0, 0, 120, 80), [0.0, 0.0, 12.0, 12.0]);
        assert_ne!(resized, first);
        let rounded = cache.id_for(&inner, rect(0, 0, 120, 80), [12.0; 4]);
        assert_ne!(rounded, resized);
    }
}
