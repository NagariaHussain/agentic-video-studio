use gpui::{Bounds, PathBuilder, Rgba, canvas, div, fill, point, prelude::*, px, size};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum HudIcon {
    Play,
    Pause,
    Replay,
}

pub fn paint_playback_icon(
    icon: HudIcon,
    bounds: Bounds<gpui::Pixels>,
    scale: f32,
    color: Rgba,
    window: &mut gpui::Window,
) {
    let cx = f32::from(bounds.origin.x) + f32::from(bounds.size.width) * 0.5;
    let cy = f32::from(bounds.origin.y) + f32::from(bounds.size.height) * 0.5;

    match icon {
        HudIcon::Play => {
            let mut builder = PathBuilder::fill();
            builder.move_to(point(px(cx - 7.5 * scale), px(cy - 12.5 * scale)));
            builder.line_to(point(px(cx + 13.5 * scale), px(cy)));
            builder.line_to(point(px(cx - 7.5 * scale), px(cy + 12.5 * scale)));
            builder.close();
            if let Ok(path) = builder.build() {
                window.paint_path(path, color);
            }
        }
        HudIcon::Pause => {
            let bar_w = (6.0 * scale).max(2.0);
            let bar_h = 22.0 * scale;
            let half_h = bar_h * 0.5;
            let offset = (9.5 * scale).max(bar_w + 1.0);
            window.paint_quad(fill(
                Bounds::new(
                    point(px(cx - offset), px(cy - half_h)),
                    size(px(bar_w), px(bar_h)),
                ),
                color,
            ));
            window.paint_quad(fill(
                Bounds::new(
                    point(px(cx + offset - bar_w), px(cy - half_h)),
                    size(px(bar_w), px(bar_h)),
                ),
                color,
            ));
        }
        HudIcon::Replay => {
            let r = 11.5 * scale;
            let cy_c = cy + 1.2 * scale;
            let stroke_w = (2.6 * scale).max(1.4);
            let segments = 32usize;
            let start_angle = std::f32::consts::PI;
            let end_angle = -std::f32::consts::FRAC_PI_2;
            let mut arc = PathBuilder::stroke(px(stroke_w));
            for i in 0..=segments {
                let frac = i as f32 / segments as f32;
                let a = start_angle + (end_angle - start_angle) * frac;
                let pt = point(px(cx + r * a.cos()), px(cy_c + r * a.sin()));
                if i == 0 {
                    arc.move_to(pt);
                } else {
                    arc.line_to(pt);
                }
            }
            if let Ok(path) = arc.build() {
                window.paint_path(path, color);
            }

            let tip_y = cy_c - r;
            let head_len = (5.8 * scale).max(2.5);
            let head_back = (1.5 * scale).max(0.7);
            let head_half_h = (4.8 * scale).max(2.1);
            let mut arrow = PathBuilder::fill();
            arrow.move_to(point(px(cx - head_len), px(tip_y)));
            arrow.line_to(point(px(cx + head_back), px(tip_y - head_half_h)));
            arrow.line_to(point(px(cx + head_back), px(tip_y + head_half_h)));
            arrow.close();
            if let Ok(path) = arrow.build() {
                window.paint_path(path, color);
            }
        }
    }
}

pub fn render_playback_icon(
    icon: HudIcon,
    px_size: f32,
    scale: f32,
    color: Rgba,
) -> impl IntoElement {
    div().size(px(px_size)).flex_shrink_0().child(
        canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                paint_playback_icon(icon, bounds, scale, color, window);
            },
        )
        .size_full(),
    )
}

pub fn render_fullscreen_icon(is_fs: bool, color: Rgba) -> impl IntoElement {
    div().size(px(14.0)).flex_shrink_0().child(
        canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let x0 = f32::from(bounds.origin.x) + 1.5;
                let y0 = f32::from(bounds.origin.y) + 1.5;
                let w = (f32::from(bounds.size.width) - 3.0).max(6.0);
                let h = (f32::from(bounds.size.height) - 3.0).max(6.0);
                let x1 = x0 + w;
                let y1 = y0 + h;
                let arm = 3.8f32;
                let t = 1.4f32;
                if !is_fs {
                    window.paint_quad(fill(Bounds::new(point(px(x0), px(y0)), size(px(arm), px(t))), color));
                    window.paint_quad(fill(Bounds::new(point(px(x0), px(y0)), size(px(t), px(arm))), color));
                    window.paint_quad(fill(Bounds::new(point(px(x1 - arm), px(y0)), size(px(arm), px(t))), color));
                    window.paint_quad(fill(Bounds::new(point(px(x1 - t), px(y0)), size(px(t), px(arm))), color));
                    window.paint_quad(fill(Bounds::new(point(px(x0), px(y1 - t)), size(px(arm), px(t))), color));
                    window.paint_quad(fill(Bounds::new(point(px(x0), px(y1 - arm)), size(px(t), px(arm))), color));
                    window.paint_quad(fill(Bounds::new(point(px(x1 - arm), px(y1 - t)), size(px(arm), px(t))), color));
                    window.paint_quad(fill(Bounds::new(point(px(x1 - t), px(y1 - arm)), size(px(t), px(arm))), color));
                } else {
                    let ix0 = x0 + 3.0;
                    let iy0 = y0 + 3.0;
                    let ix1 = x1 - 3.0;
                    let iy1 = y1 - 3.0;
                    window.paint_quad(fill(Bounds::new(point(px(x0), px(iy0)), size(px(3.0 + t), px(t))), color));
                    window.paint_quad(fill(Bounds::new(point(px(ix0), px(y0)), size(px(t), px(3.0 + t))), color));
                    window.paint_quad(fill(Bounds::new(point(px(ix1 - t), px(iy0)), size(px(3.0 + t), px(t))), color));
                    window.paint_quad(fill(Bounds::new(point(px(ix1 - t), px(y0)), size(px(t), px(3.0 + t))), color));
                    window.paint_quad(fill(Bounds::new(point(px(x0), px(iy1 - t)), size(px(3.0 + t), px(t))), color));
                    window.paint_quad(fill(Bounds::new(point(px(ix0), px(iy1 - t)), size(px(t), px(3.0 + t))), color));
                    window.paint_quad(fill(Bounds::new(point(px(ix1 - t), px(iy1 - t)), size(px(3.0 + t), px(t))), color));
                    window.paint_quad(fill(Bounds::new(point(px(ix1 - t), px(iy1 - t)), size(px(t), px(3.0 + t))), color));
                }
            },
        )
        .size_full(),
    )
}

/// Crisp Sun (in Dark mode, switches to Light) or Moon (in Light mode, switches to Dark).
pub fn render_theme_icon(is_dark: bool, color: Rgba) -> impl IntoElement {
    div().size(px(14.0)).flex_shrink_0().child(
        canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let cx = f32::from(bounds.origin.x) + f32::from(bounds.size.width) * 0.5;
                let cy = f32::from(bounds.origin.y) + f32::from(bounds.size.height) * 0.5;
                if is_dark {
                    // Sun circle
                    let r = 2.8f32;
                    let mut circle = PathBuilder::stroke(px(1.3));
                    for i in 0..=20 {
                        let a = (i as f32 / 20.0) * std::f32::consts::TAU;
                        let pt = point(px(cx + r * a.cos()), px(cy + r * a.sin()));
                        if i == 0 {
                            circle.move_to(pt);
                        } else {
                            circle.line_to(pt);
                        }
                    }
                    if let Ok(p) = circle.build() {
                        window.paint_path(p, color);
                    }
                    // 8 short rays
                    for k in 0..8 {
                        let a = (k as f32 / 8.0) * std::f32::consts::TAU;
                        let mut ray = PathBuilder::stroke(px(1.2));
                        ray.move_to(point(px(cx + 4.4 * a.cos()), px(cy + 4.4 * a.sin())));
                        ray.line_to(point(px(cx + 5.8 * a.cos()), px(cy + 5.8 * a.sin())));
                        if let Ok(p) = ray.build() {
                            window.paint_path(p, color);
                        }
                    }
                } else {
                    // Clean crescent moon (filled geometry: outer circle minus offset inner arc)
                    let mut moon = PathBuilder::fill();
                    let r = 4.9f32;
                    let start = 0.20 * std::f32::consts::PI;
                    let end = 1.68 * std::f32::consts::PI;
                    for i in 0..=24 {
                        let frac = i as f32 / 24.0;
                        let a = start + (end - start) * frac;
                        let pt = point(px(cx + r * a.cos()), px(cy + r * a.sin()));
                        if i == 0 {
                            moon.move_to(pt);
                        } else {
                            moon.line_to(pt);
                        }
                    }
                    // Inner concave bite from end back to start
                    let icx = cx + 2.4;
                    let icy = cy - 1.3;
                    let ir = 3.9f32;
                    let i_start = 1.48 * std::f32::consts::PI;
                    let i_end = 0.42 * std::f32::consts::PI;
                    for i in 0..=18 {
                        let frac = i as f32 / 18.0;
                        let a = i_start + (i_end - i_start) * frac;
                        moon.line_to(point(px(icx + ir * a.cos()), px(icy + ir * a.sin())));
                    }
                    moon.close();
                    if let Ok(p) = moon.build() {
                        window.paint_path(p, color);
                    }
                }
            },
        )
        .size_full(),
    )
}

/// Crisp right-inspector panel icon (like macOS / Linear).
pub fn render_sidebar_icon(active: bool, color: Rgba) -> impl IntoElement {
    div().size(px(14.0)).flex_shrink_0().child(
        canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let x0 = f32::from(bounds.origin.x) + 1.0;
                let y0 = f32::from(bounds.origin.y) + 2.0;
                let w = (f32::from(bounds.size.width) - 2.0).max(8.0);
                let h = (f32::from(bounds.size.height) - 4.0).max(6.0);
                let t = 1.25f32;
                let split_x = x0 + w * 0.62;
                // Outer frame
                window.paint_quad(fill(Bounds::new(point(px(x0), px(y0)), size(px(w), px(t))), color));
                window.paint_quad(fill(Bounds::new(point(px(x0), px(y0 + h - t)), size(px(w), px(t))), color));
                window.paint_quad(fill(Bounds::new(point(px(x0), px(y0)), size(px(t), px(h))), color));
                window.paint_quad(fill(Bounds::new(point(px(x0 + w - t), px(y0)), size(px(t), px(h))), color));
                // Right pane divider
                window.paint_quad(fill(Bounds::new(point(px(split_x), px(y0)), size(px(t), px(h))), color));
                if active {
                    let mut fill_col = color;
                    fill_col.a *= 0.28;
                    window.paint_quad(fill(
                        Bounds::new(
                            point(px(split_x + t), px(y0 + t)),
                            size(px((x0 + w - t) - (split_x + t)), px(h - 2.0 * t)),
                        ),
                        fill_col,
                    ));
                }
            },
        )
        .size_full(),
    )
}

/// Crisp '+' icon for New Tab button.
pub fn render_plus_icon(color: Rgba) -> impl IntoElement {
    div().size(px(12.0)).flex_shrink_0().child(
        canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let cx = f32::from(bounds.origin.x) + f32::from(bounds.size.width) * 0.5;
                let cy = f32::from(bounds.origin.y) + f32::from(bounds.size.height) * 0.5;
                let len = 8.0f32;
                let t = 1.4f32;
                window.paint_quad(fill(
                    Bounds::new(point(px(cx - len * 0.5), px(cy - t * 0.5)), size(px(len), px(t))),
                    color,
                ));
                window.paint_quad(fill(
                    Bounds::new(point(px(cx - t * 0.5), px(cy - len * 0.5)), size(px(t), px(len))),
                    color,
                ));
            },
        )
        .size_full(),
    )
}

/// Crisp down chevron icon for compact dropdown chips.
pub fn render_chevron_icon(down: bool, color: Rgba) -> impl IntoElement {
    div().size(px(10.0)).flex_shrink_0().child(
        canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let cx = f32::from(bounds.origin.x) + f32::from(bounds.size.width) * 0.5;
                let cy = f32::from(bounds.origin.y) + f32::from(bounds.size.height) * 0.5;
                let mut path = PathBuilder::stroke(px(1.3));
                if down {
                    path.move_to(point(px(cx - 3.0), px(cy - 1.5)));
                    path.line_to(point(px(cx), px(cy + 1.8)));
                    path.line_to(point(px(cx + 3.0), px(cy - 1.5)));
                } else {
                    path.move_to(point(px(cx - 1.5), px(cy - 3.0)));
                    path.line_to(point(px(cx + 1.8), px(cy)));
                    path.line_to(point(px(cx - 1.5), px(cy + 3.0)));
                }
                if let Ok(p) = path.build() {
                    window.paint_path(p, color);
                }
            },
        )
        .size_full(),
    )
}

/// Crisp callout box icon for the Region/Box annotation button.
pub fn render_box_icon(color: Rgba) -> impl IntoElement {
    div().size(px(12.0)).flex_shrink_0().child(
        canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let x0 = f32::from(bounds.origin.x) + 1.5;
                let y0 = f32::from(bounds.origin.y) + 2.0;
                let w = (f32::from(bounds.size.width) - 3.0).max(6.0);
                let h = (f32::from(bounds.size.height) - 4.0).max(5.0);
                let t = 1.25f32;
                window.paint_quad(fill(Bounds::new(point(px(x0), px(y0)), size(px(w), px(t))), color));
                window.paint_quad(fill(Bounds::new(point(px(x0), px(y0 + h - t)), size(px(w), px(t))), color));
                window.paint_quad(fill(Bounds::new(point(px(x0), px(y0)), size(px(t), px(h))), color));
                window.paint_quad(fill(Bounds::new(point(px(x0 + w - t), px(y0)), size(px(t), px(h))), color));
                // Tiny corner dots
                let d = 2.4f32;
                for (dx, dy) in [(x0 - 0.6, y0 - 0.6), (x0 + w - d + 0.6, y0 + h - d + 0.6)] {
                    window.paint_quad(fill(Bounds::new(point(px(dx), px(dy)), size(px(d), px(d))), color));
                }
            },
        )
        .size_full(),
    )
}

/// Crisp image frame icon for Attach Image button.
pub fn render_image_icon(color: Rgba) -> impl IntoElement {
    div().size(px(12.0)).flex_shrink_0().child(
        canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let x0 = f32::from(bounds.origin.x) + 1.0;
                let y0 = f32::from(bounds.origin.y) + 1.8;
                let w = (f32::from(bounds.size.width) - 2.0).max(7.0);
                let h = (f32::from(bounds.size.height) - 3.6).max(6.0);
                let t = 1.2f32;
                window.paint_quad(fill(Bounds::new(point(px(x0), px(y0)), size(px(w), px(t))), color));
                window.paint_quad(fill(Bounds::new(point(px(x0), px(y0 + h - t)), size(px(w), px(t))), color));
                window.paint_quad(fill(Bounds::new(point(px(x0), px(y0)), size(px(t), px(h))), color));
                window.paint_quad(fill(Bounds::new(point(px(x0 + w - t), px(y0)), size(px(t), px(h))), color));
                // Mountain line inside
                let mut mtn = PathBuilder::stroke(px(1.15));
                mtn.move_to(point(px(x0 + 1.6), px(y0 + h - 2.0)));
                mtn.line_to(point(px(x0 + w * 0.42), px(y0 + h * 0.45)));
                mtn.line_to(point(px(x0 + w * 0.64), px(y0 + h * 0.68)));
                mtn.line_to(point(px(x0 + w * 0.8), px(y0 + h * 0.52)));
                mtn.line_to(point(px(x0 + w - 1.6), px(y0 + h - 2.0)));
                if let Ok(p) = mtn.build() {
                    window.paint_path(p, color);
                }
            },
        )
        .size_full(),
    )
}

/// Minimal empty-state icon (clean outline note/film card).
pub fn render_empty_icon(color: Rgba) -> impl IntoElement {
    div().size(px(28.0)).flex_shrink_0().child(
        canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let x0 = f32::from(bounds.origin.x) + 3.0;
                let y0 = f32::from(bounds.origin.y) + 4.0;
                let w = (f32::from(bounds.size.width) - 6.0).max(12.0);
                let h = (f32::from(bounds.size.height) - 8.0).max(12.0);
                let t = 1.5f32;
                window.paint_quad(fill(Bounds::new(point(px(x0), px(y0)), size(px(w), px(t))), color));
                window.paint_quad(fill(Bounds::new(point(px(x0), px(y0 + h - t)), size(px(w), px(t))), color));
                window.paint_quad(fill(Bounds::new(point(px(x0), px(y0)), size(px(t), px(h))), color));
                window.paint_quad(fill(Bounds::new(point(px(x0 + w - t), px(y0)), size(px(t), px(h))), color));
                // Two subtle text lines inside
                window.paint_quad(fill(
                    Bounds::new(point(px(x0 + 4.5), px(y0 + 6.5)), size(px(w - 9.0), px(1.5))),
                    color,
                ));
                window.paint_quad(fill(
                    Bounds::new(point(px(x0 + 4.5), px(y0 + 11.5)), size(px((w - 9.0) * 0.65), px(1.5))),
                    color,
                ));
            },
        )
        .size_full(),
    )
}

/// Crisp checkmark icon.
pub fn render_check_icon(px_size: f32, color: Rgba) -> impl IntoElement {
    div().size(px(px_size)).flex_shrink_0().child(
        canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let x0 = f32::from(bounds.origin.x);
                let y0 = f32::from(bounds.origin.y);
                let w = f32::from(bounds.size.width);
                let h = f32::from(bounds.size.height);
                let mut path = PathBuilder::stroke(px(1.5));
                path.move_to(point(px(x0 + w * 0.2), px(y0 + h * 0.54)));
                path.line_to(point(px(x0 + w * 0.42), px(y0 + h * 0.76)));
                path.line_to(point(px(x0 + w * 0.82), px(y0 + h * 0.28)));
                if let Ok(p) = path.build() {
                    window.paint_path(p, color);
                }
            },
        )
        .size_full(),
    )
}
