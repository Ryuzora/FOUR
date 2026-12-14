//! Crisp 24×24 Lucide-style vector icons stroked natively in Direct2D.
//!
//! Zero external files, zero extra crates, infinite DPI sharpness, and automatic
//! theme color tinting using `D2D1_CAP_STYLE_ROUND` + `D2D1_LINE_JOIN_ROUND`.

use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::{
    D2D1_CAP_STYLE_ROUND, D2D1_DASH_STYLE_SOLID, D2D1_ELLIPSE, D2D1_LINE_JOIN_ROUND,
    D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES1, ID2D1Brush, ID2D1DeviceContext,
    ID2D1Factory1, ID2D1StrokeStyle,
};
use windows::core::Interface;
use windows_numerics::Vector2;

/// Creates a reusable rounded-cap, rounded-join Direct2D stroke style matching Lucide's SVG spec.
pub unsafe fn create_lucide_stroke_style(factory: &ID2D1Factory1) -> Option<ID2D1StrokeStyle> {
    let props = D2D1_STROKE_STYLE_PROPERTIES1 {
        startCap: D2D1_CAP_STYLE_ROUND,
        endCap: D2D1_CAP_STYLE_ROUND,
        dashCap: D2D1_CAP_STYLE_ROUND,
        lineJoin: D2D1_LINE_JOIN_ROUND,
        miterLimit: 2.0,
        dashStyle: D2D1_DASH_STYLE_SOLID,
        ..Default::default()
    };
    unsafe {
        factory
            .CreateStrokeStyle(&props, None)
            .ok()
            .and_then(|s| s.cast::<ID2D1StrokeStyle>().ok())
    }
}

/// Maps a semantic FOUR builtin icon tag onto a 24×24 Lucide vector drawing inside `bounds`.
pub unsafe fn draw_lucide_icon(
    ctx: &ID2D1DeviceContext,
    tag: &str,
    bounds: D2D_RECT_F,
    brush: &ID2D1Brush,
    stroke_style: Option<&ID2D1StrokeStyle>,
) {
    let w = (bounds.right - bounds.left).max(8.0);
    let h = (bounds.bottom - bounds.top).max(8.0);
    let size = w.min(h);
    let ox = bounds.left + (w - size) * 0.5;
    let oy = bounds.top + (h - size) * 0.5;
    let s = size / 24.0;
    let sw = (1.9 * s).max(1.25);

    let pt = |x: f32, y: f32| Vector2 {
        x: ox + x * s,
        y: oy + y * s,
    };
    let line = |x1: f32, y1: f32, x2: f32, y2: f32| unsafe {
        ctx.DrawLine(pt(x1, y1), pt(x2, y2), brush, sw, stroke_style);
    };
    let circle = |cx: f32, cy: f32, r: f32| unsafe {
        let e = D2D1_ELLIPSE {
            point: pt(cx, cy),
            radiusX: r * s,
            radiusY: r * s,
        };
        ctx.DrawEllipse(&e, brush, sw, stroke_style);
    };
    let rrect = |x1: f32, y1: f32, x2: f32, y2: f32, r: f32| unsafe {
        let rr = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: ox + x1 * s,
                top: oy + y1 * s,
                right: ox + x2 * s,
                bottom: oy + y2 * s,
            },
            radiusX: r * s,
            radiusY: r * s,
        };
        ctx.DrawRoundedRectangle(&rr, brush, sw, stroke_style);
    };

    match tag {
        // Lucide `terminal`: >_ inside rounded frame
        "CMD" | "PS" | "TERM" | "OUT" => {
            rrect(3.0, 4.0, 21.0, 20.0, 2.5);
            line(7.0, 9.0, 10.5, 12.0);
            line(10.5, 12.0, 7.0, 15.0);
            line(12.5, 15.0, 17.0, 15.0);
        }
        // Lucide `shield`: elevated admin
        "ADMIN" => {
            line(12.0, 3.0, 19.0, 6.0);
            line(19.0, 6.0, 19.0, 12.5);
            line(19.0, 12.5, 12.0, 21.0);
            line(12.0, 21.0, 5.0, 12.5);
            line(5.0, 12.5, 5.0, 6.0);
            line(5.0, 6.0, 12.0, 3.0);
            line(12.0, 8.5, 12.0, 13.0);
            circle(12.0, 16.2, 0.7);
        }
        // Lucide `calculator`
        "CALC" => {
            rrect(4.0, 2.5, 20.0, 21.5, 2.5);
            rrect(7.5, 5.5, 16.5, 9.5, 1.0);
            circle(8.5, 13.5, 0.8);
            circle(12.0, 13.5, 0.8);
            circle(15.5, 13.5, 0.8);
            circle(8.5, 17.5, 0.8);
            circle(12.0, 17.5, 0.8);
            line(15.5, 16.5, 15.5, 18.5);
        }
        // Lucide `folder`
        "DIR" => {
            line(3.0, 6.5, 9.5, 6.5);
            line(9.5, 6.5, 11.5, 8.8);
            line(11.5, 8.8, 21.0, 8.8);
            line(21.0, 8.8, 21.0, 19.0);
            line(21.0, 19.0, 3.0, 19.0);
            line(3.0, 19.0, 3.0, 6.5);
        }
        // Lucide `file-text`
        "FILE" => {
            line(6.0, 3.0, 14.5, 3.0);
            line(14.5, 3.0, 19.0, 7.5);
            line(19.0, 7.5, 19.0, 21.0);
            line(19.0, 21.0, 6.0, 21.0);
            line(6.0, 21.0, 6.0, 3.0);
            line(14.2, 3.2, 14.2, 7.8);
            line(14.2, 7.8, 18.8, 7.8);
            line(9.0, 12.5, 15.5, 12.5);
            line(9.0, 16.2, 14.0, 16.2);
        }
        // Lucide `globe` / `search`
        "WEB" => {
            circle(11.0, 11.0, 7.2);
            line(16.3, 16.3, 21.0, 21.0);
        }
        // Lucide `external-link`
        "URL" => {
            line(14.0, 4.0, 20.0, 4.0);
            line(20.0, 4.0, 20.0, 10.0);
            line(10.0, 14.0, 20.0, 4.0);
            line(18.0, 13.5, 18.0, 19.5);
            line(18.0, 19.5, 4.5, 19.5);
            line(4.5, 19.5, 4.5, 6.0);
            line(4.5, 6.0, 10.5, 6.0);
        }
        // Lucide `sparkles` / `help-circle`
        "HELP" => {
            circle(12.0, 12.0, 9.0);
            line(9.8, 9.2, 11.2, 7.8);
            line(11.2, 7.8, 13.4, 7.8);
            line(13.4, 7.8, 14.4, 9.5);
            line(14.4, 9.5, 12.0, 11.8);
            line(12.0, 11.8, 12.0, 13.4);
            circle(12.0, 16.8, 0.7);
        }
        // Lucide `sliders-horizontal`
        "SETTINGS" => {
            line(4.0, 7.0, 10.0, 7.0);
            line(14.0, 7.0, 20.0, 7.0);
            circle(12.0, 7.0, 2.0);
            line(4.0, 17.0, 12.0, 17.0);
            line(16.0, 17.0, 20.0, 17.0);
            circle(14.0, 17.0, 2.0);
        }
        // Lucide `palette`
        "PALETTE" => {
            circle(12.0, 12.0, 9.0);
            circle(8.5, 10.5, 1.1);
            circle(11.5, 7.8, 1.1);
            circle(15.5, 10.2, 1.1);
            circle(14.5, 15.0, 1.4);
        }
        // Lucide `rotate-cw`
        "REFRESH" => {
            circle(12.0, 12.0, 8.0);
            line(16.5, 4.8, 20.2, 5.2);
            line(20.2, 5.2, 19.5, 8.8);
        }
        // Lucide `zap`
        "ZAP" => {
            line(13.0, 2.5, 5.0, 13.5);
            line(5.0, 13.5, 12.0, 13.5);
            line(12.0, 13.5, 11.0, 21.5);
            line(11.0, 21.5, 19.0, 10.5);
            line(19.0, 10.5, 12.0, 10.5);
            line(12.0, 10.5, 13.0, 2.5);
        }
        // Lucide `music`
        "MEDIA" => {
            line(9.0, 18.0, 9.0, 6.0);
            line(9.0, 6.0, 19.0, 4.0);
            line(19.0, 4.0, 19.0, 16.0);
            circle(6.8, 18.0, 2.3);
            circle(16.8, 16.0, 2.3);
        }
        // Lucide `play`
        "PLAY" => {
            line(7.0, 4.5, 19.0, 12.0);
            line(19.0, 12.0, 7.0, 19.5);
            line(7.0, 19.5, 7.0, 4.5);
        }
        // Lucide `pause`
        "PAUSE" => {
            rrect(6.5, 4.5, 10.2, 19.5, 1.2);
            rrect(13.8, 4.5, 17.5, 19.5, 1.2);
        }
        // Lucide `skip-forward`
        "NEXT" => {
            line(5.5, 5.0, 15.5, 12.0);
            line(15.5, 12.0, 5.5, 19.0);
            line(5.5, 19.0, 5.5, 5.0);
            line(18.5, 5.5, 18.5, 18.5);
        }
        // Lucide `skip-back`
        "PREV" => {
            line(18.5, 5.0, 8.5, 12.0);
            line(8.5, 12.0, 18.5, 19.0);
            line(18.5, 19.0, 18.5, 5.0);
            line(5.5, 5.5, 5.5, 18.5);
        }
        // Lucide `volume-2`
        "VOL" => {
            line(4.0, 9.5, 8.0, 9.5);
            line(8.0, 9.5, 13.0, 5.5);
            line(13.0, 5.5, 13.0, 18.5);
            line(13.0, 18.5, 8.0, 14.5);
            line(8.0, 14.5, 4.0, 14.5);
            line(4.0, 14.5, 4.0, 9.5);
            line(16.8, 9.2, 18.2, 12.0);
            line(18.2, 12.0, 16.8, 14.8);
        }
        // Lucide `volume-x`
        "MUTE" => {
            line(4.0, 9.5, 8.0, 9.5);
            line(8.0, 9.5, 13.0, 5.5);
            line(13.0, 5.5, 13.0, 18.5);
            line(13.0, 18.5, 8.0, 14.5);
            line(8.0, 14.5, 4.0, 14.5);
            line(4.0, 14.5, 4.0, 9.5);
            line(16.5, 9.5, 21.0, 14.5);
            line(21.0, 9.5, 16.5, 14.5);
        }
        // Lucide `mic`
        "MIC" => {
            rrect(9.0, 3.0, 15.0, 13.5, 3.0);
            line(6.0, 11.5, 7.5, 15.8);
            line(7.5, 15.8, 12.0, 17.2);
            line(12.0, 17.2, 16.5, 15.8);
            line(16.5, 15.8, 18.0, 11.5);
            line(12.0, 17.2, 12.0, 21.0);
            line(8.5, 21.0, 15.5, 21.0);
        }
        // Lucide `sun`
        "SUN" => {
            circle(12.0, 12.0, 4.2);
            line(12.0, 2.5, 12.0, 4.8);
            line(12.0, 19.2, 12.0, 21.5);
            line(2.5, 12.0, 4.8, 12.0);
            line(19.2, 12.0, 21.5, 12.0);
            line(5.3, 5.3, 6.9, 6.9);
            line(17.1, 17.1, 18.7, 18.7);
            line(18.7, 5.3, 17.1, 6.9);
            line(6.9, 17.1, 5.3, 18.7);
        }
        // Lucide `wifi`
        "WIFI" => {
            line(3.5, 9.0, 12.0, 5.2);
            line(12.0, 5.2, 20.5, 9.0);
            line(6.5, 13.0, 12.0, 10.4);
            line(12.0, 10.4, 17.5, 13.0);
            circle(12.0, 18.0, 1.2);
        }
        // Lucide `bluetooth`
        "BT" => {
            line(7.0, 7.0, 17.0, 17.0);
            line(17.0, 17.0, 12.0, 21.5);
            line(12.0, 21.5, 12.0, 2.5);
            line(12.0, 2.5, 17.0, 7.0);
            line(17.0, 7.0, 7.0, 17.0);
        }
        // Lucide `lock`
        "LOCK" => {
            rrect(5.0, 11.0, 19.0, 21.0, 2.2);
            line(8.0, 11.0, 8.0, 7.2);
            line(8.0, 7.2, 10.2, 4.5);
            line(10.2, 4.5, 13.8, 4.5);
            line(13.8, 4.5, 16.0, 7.2);
            line(16.0, 7.2, 16.0, 11.0);
        }
        // Lucide `moon`
        "MOON" => {
            circle(12.0, 12.5, 7.5);
            line(14.5, 5.5, 11.5, 11.5);
            line(11.5, 11.5, 17.5, 15.5);
        }
        // Lucide `power`
        "POWER" => {
            line(12.0, 3.0, 12.0, 11.5);
            line(7.0, 6.5, 4.5, 11.5);
            line(4.5, 11.5, 6.2, 17.8);
            line(6.2, 17.8, 12.0, 20.5);
            line(12.0, 20.5, 17.8, 17.8);
            line(17.8, 17.8, 19.5, 11.5);
            line(19.5, 11.5, 17.0, 6.5);
        }
        // Lucide `log-out`
        "LOGOUT" => {
            line(9.0, 20.0, 5.0, 20.0);
            line(5.0, 20.0, 5.0, 4.0);
            line(5.0, 4.0, 9.0, 4.0);
            line(10.0, 12.0, 20.0, 12.0);
            line(16.0, 8.0, 20.0, 12.0);
            line(20.0, 12.0, 16.0, 16.0);
        }
        // Lucide `trash-2`
        "TRASH" => {
            line(4.0, 6.5, 20.0, 6.5);
            line(9.0, 6.5, 9.5, 4.0);
            line(9.5, 4.0, 14.5, 4.0);
            line(14.5, 4.0, 15.0, 6.5);
            rrect(6.2, 6.5, 17.8, 20.5, 2.0);
            line(10.2, 10.5, 10.2, 16.8);
            line(13.8, 10.5, 13.8, 16.8);
        }
        // Lucide `qr-code`
        "QR" => {
            rrect(3.5, 3.5, 10.0, 10.0, 1.2);
            rrect(14.0, 3.5, 20.5, 10.0, 1.2);
            rrect(3.5, 14.0, 10.0, 20.5, 1.2);
            line(14.5, 14.5, 14.5, 20.0);
            line(18.5, 14.5, 20.2, 14.5);
            line(18.5, 18.0, 20.2, 20.0);
        }
        // Lucide `camera` / `aperture`
        "CAMERA" => {
            rrect(3.0, 6.5, 21.0, 19.5, 2.5);
            line(8.5, 6.5, 10.0, 4.2);
            line(10.0, 4.2, 14.0, 4.2);
            line(14.0, 4.2, 15.5, 6.5);
            circle(12.0, 13.2, 3.4);
        }
        // Lucide `scan-text`
        "SCAN" => {
            line(4.0, 8.0, 4.0, 4.5);
            line(4.0, 4.5, 7.5, 4.5);
            line(16.5, 4.5, 20.0, 4.5);
            line(20.0, 4.5, 20.0, 8.0);
            line(4.0, 16.0, 4.0, 19.5);
            line(4.0, 19.5, 7.5, 19.5);
            line(16.5, 19.5, 20.0, 19.5);
            line(20.0, 19.5, 20.0, 16.0);
            line(7.5, 9.5, 16.5, 9.5);
            line(7.5, 13.0, 16.5, 13.0);
            line(7.5, 16.5, 13.0, 16.5);
        }
        // Lucide `download`
        "DOWNLOAD" => {
            line(12.0, 3.5, 12.0, 15.0);
            line(7.5, 11.0, 12.0, 15.5);
            line(12.0, 15.5, 16.5, 11.0);
            line(4.5, 17.5, 4.5, 20.0);
            line(4.5, 20.0, 19.5, 20.0);
            line(19.5, 20.0, 19.5, 17.5);
        }
        // Lucide `copy`
        "COPY" => {
            rrect(9.0, 9.0, 20.0, 20.0, 2.0);
            line(15.0, 9.0, 15.0, 5.5);
            line(15.0, 5.5, 4.5, 5.5);
            line(4.5, 5.5, 4.5, 15.5);
            line(4.5, 15.5, 9.0, 15.5);
        }
        // Lucide `x-octagon` / `x-circle`
        "KILL" => {
            circle(12.0, 12.0, 9.0);
            line(9.0, 9.0, 15.0, 15.0);
            line(15.0, 9.0, 9.0, 15.0);
        }
        // Lucide `info` / fallback
        _ => {
            circle(12.0, 12.0, 9.0);
            line(12.0, 11.2, 12.0, 16.5);
            circle(12.0, 8.0, 0.7);
        }
    }
}
