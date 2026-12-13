//! Colour wheel and screen eyedropper used in Settings → Colors.

use eframe::egui::{self, Color32, Sense, Stroke, Vec2};
use egui::ecolor::Hsva;

/// Hue/saturation wheel plus a brightness slider and hex field. Returns true
/// when the colour changed.
pub fn wheel(ui: &mut egui::Ui, rgb: &mut [u8; 3], hsv_state: &mut Option<Hsva>) -> bool {
    let current = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
    // Keep hue/saturation stable when brightness is 0 (black has no hue).
    let mut hsva = match *hsv_state {
        Some(h) if Color32::from(h).to_srgba_unmultiplied()[..3] == rgb[..] => h,
        _ => Hsva::from(current),
    };
    let mut changed = false;
    let size = 168.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click_and_drag());
    let c = rect.center();
    let r = size / 2.0 - 2.0;
    // Disc: hue around, saturation outward, at full brightness so the
    // colours stay visible; the slider below sets brightness.
    let mut mesh = egui::Mesh::default();
    let (seg, rings) = (96usize, 12usize);
    let col = |h: f32, s: f32| Color32::from(Hsva::new(h, s, 1.0, 1.0));
    let center_idx = mesh.vertices.len() as u32;
    mesh.colored_vertex(c, Color32::WHITE);
    for ring in 1..=rings {
        let s = ring as f32 / rings as f32;
        for i in 0..seg {
            let a = i as f32 / seg as f32 * std::f32::consts::TAU;
            mesh.colored_vertex(c + Vec2::angled(a) * r * s, col(i as f32 / seg as f32, s));
        }
    }
    let vid = |ring: usize, i: usize| -> u32 { center_idx + 1 + ((ring - 1) * seg + (i % seg)) as u32 };
    for i in 0..seg {
        mesh.add_triangle(center_idx, vid(1, i), vid(1, i + 1));
    }
    for ring in 1..rings {
        for i in 0..seg {
            let (a, b, cc, d) = (vid(ring, i), vid(ring, i + 1), vid(ring + 1, i), vid(ring + 1, i + 1));
            mesh.add_triangle(a, b, cc);
            mesh.add_triangle(b, d, cc);
        }
    }
    ui.painter().add(egui::Shape::mesh(mesh));
    ui.painter().circle_stroke(c, r, Stroke::new(1.0, ui.visuals().widgets.noninteractive.bg_stroke.color));
    if let Some(p) = resp.interact_pointer_pos() {
        let d = p - c;
        hsva.h = (d.y.atan2(d.x) / std::f32::consts::TAU).rem_euclid(1.0);
        hsva.s = (d.length() / r).clamp(0.0, 1.0);
        if hsva.v < 0.05 {
            hsva.v = 1.0;
        }
        changed = true;
    }
    let marker = c + Vec2::angled(hsva.h * std::f32::consts::TAU) * r * hsva.s;
    ui.painter().circle_stroke(marker, 5.0, Stroke::new(2.0, Color32::BLACK));
    ui.painter().circle_stroke(marker, 4.0, Stroke::new(1.5, Color32::WHITE));
    ui.horizontal(|ui| {
        ui.label("Brightness");
        if ui.add(egui::Slider::new(&mut hsva.v, 0.0..=1.0).show_value(false)).changed() {
            changed = true;
        }
    });
    if changed {
        let out = Color32::from(hsva);
        *rgb = [out.r(), out.g(), out.b()];
    }
    *hsv_state = Some(hsva);
    // Hex entry.
    ui.horizontal(|ui| {
        ui.label("Hex");
        let mut hex = format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2]);
        if ui.add(egui::TextEdit::singleline(&mut hex).desired_width(80.0)).changed() {
            if let Some(v) = parse_hex(&hex) {
                *rgb = v;
                *hsv_state = None;
                changed = true;
            }
        }
    });
    changed
}

pub fn parse_hex(s: &str) -> Option<[u8; 3]> {
    let h = s.trim().trim_start_matches('#');
    if h.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(h, 16).ok()?;
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}

/// Screen colour under the mouse cursor (anywhere on the desktop).
#[cfg(windows)]
pub fn pixel_under_cursor() -> Option<[u8; 3]> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::Graphics::Gdi::{GetDC, GetPixel, ReleaseDC};
    use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;
    unsafe {
        let mut p = POINT { x: 0, y: 0 };
        if GetCursorPos(&mut p) == 0 {
            return None;
        }
        let dc = GetDC(std::ptr::null_mut());
        if dc.is_null() {
            return None;
        }
        let c = GetPixel(dc, p.x, p.y);
        ReleaseDC(std::ptr::null_mut(), dc);
        if c == 0xFFFF_FFFF {
            return None; // CLR_INVALID
        }
        Some([(c & 0xFF) as u8, ((c >> 8) & 0xFF) as u8, ((c >> 16) & 0xFF) as u8])
    }
}

#[cfg(not(windows))]
pub fn pixel_under_cursor() -> Option<[u8; 3]> {
    None
}

/// Is the left mouse button down now, or was it pressed since the last call
/// (anywhere on screen)? Catches clicks shorter than one frame.
#[cfg(windows)]
pub fn left_button_down() -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
    unsafe { (GetAsyncKeyState(VK_LBUTTON as i32) as u16 & 0x8001) != 0 }
}

#[cfg(not(windows))]
pub fn left_button_down() -> bool {
    false
}

/// Small filled swatch with an outline.
pub fn swatch(ui: &egui::Ui, rect: egui::Rect, color: Color32) {
    ui.painter().rect_filled(rect, 3.0, color);
    ui.painter().rect_stroke(rect, 3.0, Stroke::new(1.0, ui.visuals().widgets.inactive.fg_stroke.color), egui::StrokeKind::Inside);
}
