//! Painting the badge that follows the pointer while files are dragged.

use super::*;

/// Small folder or document glyph inside the floating drag-and-drop badge.
pub(super) fn drag_item_icon(x: f32, y: f32, size: f32, is_dir: bool) -> Option<Path> {
    let mut pb = PathBuilder::new();
    if is_dir {
        let top = y + size * 0.14;
        let tab_r = x + size * 0.44;
        let step_y = y + size * 0.30;
        let right = x + size;
        let bottom = y + size * 0.88;
        pb.move_to(x + 1.5, top);
        pb.line_to(tab_r, top);
        pb.line_to(tab_r + 2.0, step_y);
        pb.line_to(right - 1.5, step_y);
        pb.line_to(right, step_y + 1.5);
        pb.line_to(right, bottom - 1.5);
        pb.line_to(right - 1.5, bottom);
        pb.line_to(x + 1.5, bottom);
        pb.line_to(x, bottom - 1.5);
        pb.line_to(x, top + 1.5);
        pb.close();
    } else {
        let left = x + size * 0.14;
        let right = x + size * 0.86;
        let top = y + size * 0.06;
        let bottom = y + size * 0.94;
        let fold = size * 0.28;
        pb.move_to(left, top);
        pb.line_to(right - fold, top);
        pb.line_to(right, top + fold);
        pb.line_to(right, bottom);
        pb.line_to(left, bottom);
        pb.close();
    }
    pb.finish()
}

impl Painter {
    /// Paints a floating drag-and-drop badge shown next to the pointer while
    /// dragging files across applications.
    pub fn drag_badge(
        &mut self,
        title: &str,
        subtitle: &str,
        is_dir: bool,
        theme: &Theme,
        scale: Scale,
    ) -> Option<(Pixmap, Size)> {
        const MIN_W: f32 = 156.0;
        const MAX_W: f32 = 280.0;
        const HEIGHT: f32 = 44.0;
        const PAD_X: f32 = 12.0;
        const ICON_SIZE: f32 = 16.0;
        const ICON_GAP: f32 = 10.0;
        const RADIUS: f32 = 10.0;

        let max_text_room = MAX_W - PAD_X * 2.0 - ICON_SIZE - ICON_GAP;
        let (title_text, title_w) = self.fitted(title, Weight::SEMIBOLD, max_text_room);
        let (sub_text, sub_w) = self.fitted(subtitle, Weight::NORMAL, max_text_room);
        let content_w = title_w.max(sub_w);
        let logical_w = (PAD_X * 2.0 + ICON_SIZE + ICON_GAP + content_w)
            .clamp(MIN_W, MAX_W)
            .ceil() as i32;
        let size = Size::new(logical_w, HEIGHT as i32);
        let s = scale.get() as f32;
        let mut pixmap = canvas(size, scale)?;

        // Solid-leaning glass fill so the badge remains crisp over bright or dark apps.
        let bg = Rgba {
            a: theme.glass_strong.a.max(238),
            ..theme.glass_strong
        };
        let rect = rounded_rect(0.75, 0.75, size.w as f32 - 1.5, HEIGHT - 1.5, [RADIUS; 4])?;
        fill(&mut pixmap, &rect, bg, s);
        outline(&mut pixmap, &rect, theme.accent, 1.5, s);

        // Simple crisp folder or document icon painted in the accent color.
        let ix = PAD_X;
        let iy = (HEIGHT - ICON_SIZE) / 2.0;
        if let Some(icon_path) = drag_item_icon(ix, iy, ICON_SIZE, is_dir) {
            fill(&mut pixmap, &icon_path, theme.accent, s);
        }

        let text_x = PAD_X + ICON_SIZE + ICON_GAP;
        let text_room = (size.w as f32 - text_x - PAD_X).max(16.0);
        let title_area = Rect::new(text_x as i32, 5, text_room as i32, 18);
        self.text(
            &mut pixmap,
            &title_text,
            text_x,
            text_room,
            title_area,
            Weight::SEMIBOLD,
            theme.text,
            s,
        );
        let sub_area = Rect::new(text_x as i32, 22, text_room as i32, 17);
        self.text(
            &mut pixmap,
            &sub_text,
            text_x,
            text_room,
            sub_area,
            Weight::NORMAL,
            theme.accent,
            s,
        );

        Some((pixmap, size))
    }
}
