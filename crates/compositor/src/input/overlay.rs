//! The shapes drawn over the desk while a gesture is under way (drop zones,
//! the outline of a resize, the switcher of screens).

use super::*;

impl State {
    /// The hints drawn above the windows: while a window is dragged to be
    /// placed, every place it can go, the one under the pointer standing
    /// out.
    pub fn overlay(&self) -> Vec<Shape> {
        if let Some(mode) = self.screenshot_mode {
            let dim_color = Rgba {
                r: 0,
                g: 0,
                b: 0,
                a: 0x50,
            };
            match mode {
                ScreenshotMode::SelectingRegion => {
                    let mut shapes = Vec::new();
                    for screen in &self.shell.screens {
                        shapes.push(Shape {
                            outline: screen.rect,
                            area: screen.rect,
                            color: dim_color,
                            radii: [0; 4],
                            border: 0,
                        });
                    }
                    return shapes;
                }
                ScreenshotMode::DraggingRegion { start, current } => {
                    let p1 = model_point(start);
                    let p2 = model_point(current);
                    let x = p1.x.min(p2.x);
                    let y = p1.y.min(p2.y);
                    let w = (p1.x - p2.x).abs();
                    let h = (p1.y - p2.y).abs();
                    let sel = Rect::new(x, y, w, h);

                    let mut shapes = Vec::new();
                    for screen in &self.shell.screens {
                        let s = screen.rect;
                        match s.intersection(sel) {
                            Some(inter) if inter.w > 0 && inter.h > 0 => {
                                if inter.y > s.y {
                                    let band = Rect::new(s.x, s.y, s.w, inter.y - s.y);
                                    shapes.push(Shape {
                                        outline: band,
                                        area: band,
                                        color: dim_color,
                                        radii: [0; 4],
                                        border: 0,
                                    });
                                }
                                if s.bottom() > inter.bottom() {
                                    let band = Rect::new(
                                        s.x,
                                        inter.bottom(),
                                        s.w,
                                        s.bottom() - inter.bottom(),
                                    );
                                    shapes.push(Shape {
                                        outline: band,
                                        area: band,
                                        color: dim_color,
                                        radii: [0; 4],
                                        border: 0,
                                    });
                                }
                                if inter.x > s.x {
                                    let band = Rect::new(s.x, inter.y, inter.x - s.x, inter.h);
                                    shapes.push(Shape {
                                        outline: band,
                                        area: band,
                                        color: dim_color,
                                        radii: [0; 4],
                                        border: 0,
                                    });
                                }
                                if s.right() > inter.right() {
                                    let band = Rect::new(
                                        inter.right(),
                                        inter.y,
                                        s.right() - inter.right(),
                                        inter.h,
                                    );
                                    shapes.push(Shape {
                                        outline: band,
                                        area: band,
                                        color: dim_color,
                                        radii: [0; 4],
                                        border: 0,
                                    });
                                }
                            }
                            _ => {
                                shapes.push(Shape {
                                    outline: s,
                                    area: s,
                                    color: dim_color,
                                    radii: [0; 4],
                                    border: 0,
                                });
                            }
                        }
                    }

                    if w > 0 && h > 0 {
                        let accent = self.theme.accent;
                        shapes.push(Shape {
                            outline: sel,
                            area: sel,
                            color: accent,
                            radii: [0; 4],
                            border: 2,
                        });
                        shapes.push(Shape {
                            outline: sel,
                            area: sel,
                            color: Rgba { a: 0x18, ..accent },
                            radii: [0; 4],
                            border: 0,
                        });
                    }

                    return shapes;
                }
            }
        }
        let point = model_point(self.pointer_location());
        let radius = self.shell.desk.metrics().corner_radius;
        let accent = self.theme.accent;
        let tint = |alpha: u8| Rgba { a: alpha, ..accent };

        let mut shapes = Vec::new();
        let mut push_zone = |outline: Rect, aimed: bool| {
            let zone = Shape {
                outline,
                area: outline,
                color: tint(if aimed { 0xff } else { 0x8c }),
                radii: [radius; 4],
                border: 2,
            };
            // Topmost first: the outline, then its rim, then its fill.
            shapes.push(zone);
            shapes.push(Shape {
                color: self.theme.rim,
                border: 1,
                ..zone
            });
            shapes.push(Shape {
                color: tint(if aimed { 0x4d } else { 0x1a }),
                border: 0,
                ..zone
            });
        };

        if let Some(Gesture::MovingScreen { window }) = self.gesture {
            let inset = self.shell.desk.metrics().gap;
            let pointer_output = self.shell.screen_at(point).map(|screen| screen.id);
            for (rect, output) in self.shell.screen_drop_zones(window) {
                let aimed = pointer_output == Some(output);
                push_zone(rect.inset(Insets::uniform(inset)), aimed);
            }
        }
        shapes
    }
}
