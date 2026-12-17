//! Programmatic terminal glyph for the POC tray icon.
//!
//! 36×36 @2x (renders at 18×18 pt), black artwork on transparent background —
//! the template contract gpui-tray expects. Rough on purpose: phase 3 swaps
//! in a Lucide `terminal` SVG rasterized at build time.

/// Returns RGBA8 pixels (36×36, row-major, top-left origin).
///
/// `working` adds a filled dot at the top-right — the POC stand-in for the
/// 0.5.0 status dot; phase 3 uses two Lucide renders instead.
pub fn terminal_icon_rgba(working: bool) -> Vec<u8> {
    const SIZE: u32 = 36;
    let mut buf = vec![0u8; (SIZE as usize) * (SIZE as usize) * 4];

    let set = |buf: &mut Vec<u8>, x: u32, y: u32, a: u8| {
        let i = ((y * SIZE + x) * 4) as usize;
        // Template artwork is alpha-only in effect; write black with alpha.
        buf[i] = 0;
        buf[i + 1] = 0;
        buf[i + 2] = 0;
        buf[i + 3] = a.max(buf[i + 3]);
    };

    // Rounded-rect outline: inset 4, stroke 3, radius 8.
    let inset = 4.0f32;
    let stroke = 3.0f32;
    let radius = 8.0f32;
    for y in 0..SIZE {
        for x in 0..SIZE {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let in_outer = rounded_rect_sdf(
                px,
                py,
                inset,
                inset,
                SIZE as f32 - inset,
                SIZE as f32 - inset,
                radius,
            );
            let in_inner = rounded_rect_sdf(
                px,
                py,
                inset + stroke,
                inset + stroke,
                SIZE as f32 - inset - stroke,
                SIZE as f32 - inset - stroke,
                radius - stroke,
            );
            if in_outer < 0.0 && in_inner >= 0.0 {
                set(&mut buf, x, y, 255);
            }
        }
    }

    // Chevron ">" from (12,13) to (17,18) to (12,23), stroke 2.5.
    draw_segment(&mut buf, SIZE, 12.0, 13.0, 17.0, 18.0, 2.5);
    draw_segment(&mut buf, SIZE, 17.0, 18.0, 12.0, 23.0, 2.5);
    // Underscore "_" from (19,24) to (26,24), stroke 2.5.
    draw_segment(&mut buf, SIZE, 19.0, 24.0, 26.0, 24.0, 2.5);

    // Working indicator: filled dot, top-right, radius 5.
    if working {
        let (cx, cy, r) = (27.5f32, 8.5f32, 5.0f32);
        for y in 0..SIZE {
            for x in 0..SIZE {
                let dx = x as f32 + 0.5 - cx;
                let dy = y as f32 + 0.5 - cy;
                if dx * dx + dy * dy <= r * r {
                    set(&mut buf, x, y, 255);
                }
            }
        }
    }

    buf
}

/// Signed distance to a rounded rectangle (negative inside).
fn rounded_rect_sdf(x: f32, y: f32, x0: f32, y0: f32, x1: f32, y1: f32, r: f32) -> f32 {
    let cx = (x0 + x1) / 2.0;
    let cy = (y0 + y1) / 2.0;
    let hx = (x1 - x0) / 2.0 - r;
    let hy = (y1 - y0) / 2.0 - r;
    let dx = (x - cx).abs() - hx;
    let dy = (y - cy).abs() - hy;
    let outside = dx.max(dy).max(0.0);
    let inside = dx.min(dy).min(0.0);
    outside + inside - r
}

/// Paints a line segment with the given stroke width.
fn draw_segment(buf: &mut [u8], size: u32, x0: f32, y0: f32, x1: f32, y1: f32, width: f32) {
    let half = width / 2.0;
    for y in 0..size {
        for x in 0..size {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            if point_segment_distance(px, py, x0, y0, x1, y1) <= half {
                let i = ((y * size + x) * 4) as usize;
                buf[i] = 0;
                buf[i + 1] = 0;
                buf[i + 2] = 0;
                buf[i + 3] = 255;
            }
        }
    }
}

fn point_segment_distance(px: f32, py: f32, x0: f32, y0: f32, x1: f32, y1: f32) -> f32 {
    let dx = x1 - x0;
    let dy = y1 - y0;
    let len_sq = dx * dx + dy * dy;
    let t = if len_sq > 0.0 {
        (((px - x0) * dx + (py - y0) * dy) / len_sq).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let qx = x0 + t * dx;
    let qy = y0 + t * dy;
    ((px - qx) * (px - qx) + (py - qy) * (py - qy)).sqrt()
}
