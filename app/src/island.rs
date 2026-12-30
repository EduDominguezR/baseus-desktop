mod spring;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align2, Color32, CornerRadius, Id, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2,
};
use headphone_driver_api::AncMode;

use crate::{device_profile::DeviceProfile, theme};

const LAYOUT_SCALE: f32 = 0.75;
const VIEWPORT_WIDTH: f32 = 320.0 * LAYOUT_SCALE;
const VIEWPORT_HEIGHT: f32 = 200.0 * LAYOUT_SCALE;

#[derive(Default)]
pub(crate) struct Island {
    active: Option<Active>,
}

struct Active {
    opened: Instant,
    closing: Option<(Instant, f32)>,
    dismiss: Arc<AtomicBool>,
    border_set: Arc<AtomicBool>,
    #[cfg(feature = "device-images")]
    image: Arc<std::sync::Mutex<crate::device_images::DeviceImage>>,
    snapshot: Snapshot,
}

#[derive(Clone, PartialEq)]
pub(crate) struct Snapshot {
    pub(crate) name: String,
    pub(crate) style: DeviceProfile,
    pub(crate) readings: [Option<u8>; 4],
    pub(crate) anc: Option<AncMode>,
    pub(crate) lid_open: Option<bool>,
}

impl Island {
    pub(crate) fn show(&mut self, now: Instant, snapshot: Snapshot) {
        self.active = Some(Active {
            opened: now,
            closing: None,
            dismiss: Arc::new(AtomicBool::new(false)),
            border_set: Arc::new(AtomicBool::new(false)),
            #[cfg(feature = "device-images")]
            image: Arc::new(std::sync::Mutex::new(Default::default())),
            snapshot,
        });
    }

    pub(crate) fn is_active(&self) -> bool {
        self.active.is_some()
    }

    pub(crate) fn draw(&mut self, ctx: &egui::Context, now: Instant, snapshot: Option<Snapshot>) {
        let Some(active) = self.active.as_mut() else {
            return;
        };
        let id = egui::ViewportId::from_hash_of("headphones-connection-island");
        let age = now.saturating_duration_since(active.opened);
        let hold_end = spring::OPEN + spring::HOLD;
        let starts_closing = active.closing.is_none()
            && (snapshot.is_none() || active.dismiss.load(Ordering::Relaxed) || age >= hold_end);
        if starts_closing {
            active.closing = Some((now, spring::opening(age)));
        }
        let wake = if let Some((closing, _)) = active.closing {
            let age = now.saturating_duration_since(closing);
            if age >= spring::CLOSE {
                ctx.send_viewport_cmd_to(id, egui::ViewportCommand::Close);
                self.active = None;
                return;
            }
            spring::CLOSE.saturating_sub(age)
        } else {
            hold_end.saturating_sub(age)
        };
        let changed = if let Some(next) =
            snapshot.filter(|next| active.closing.is_none() && next != &active.snapshot)
        {
            active.snapshot = next;
            true
        } else {
            false
        };
        let dismiss = Arc::clone(&active.dismiss);
        let border_set = Arc::clone(&active.border_set);
        #[cfg(feature = "device-images")]
        let image = Arc::clone(&active.image);
        let snapshot = active.snapshot.clone();
        let opened = active.opened;
        let closing = active.closing;
        ctx.show_viewport_deferred(id, builder(ctx), move |ui, _| {
            if !border_set.swap(true, Ordering::Relaxed) {
                crate::custom_window_border("Conexión de audífonos");
            }
            let age = opened.elapsed();
            let (motion, scale, alpha, moving) = if let Some((started, from)) = closing {
                let closing_age = started.elapsed();
                let tail = spring::closing(closing_age);
                (
                    from * tail,
                    0.9 + (0.85 + 0.15 * from - 0.9) * tail,
                    from.clamp(0.0, 1.0) * tail,
                    closing_age < spring::CLOSE,
                )
            } else {
                let progress = spring::opening(age);
                (
                    progress,
                    0.85 + 0.15 * progress,
                    progress.clamp(0.0, 1.0),
                    age < spring::OPEN,
                )
            };
            if moving {
                ui.ctx().request_repaint_after(Duration::from_millis(12));
            }
            if baseus_transport::debug::is_enabled() {
                baseus_transport::debug::note(&format!(
                    "isla frame={} ms={}",
                    ui.ctx().cumulative_frame_nr(),
                    age.as_millis(),
                ));
            }
            let response = ui.interact(ui.max_rect(), Id::unique("island-close"), Sense::click());
            response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, true, "Cerrar aviso de conexión")
            });
            let focused = response.has_focus();
            let texture = None;
            #[cfg(feature = "device-images")]
            let texture = image
                .lock()
                .ok()
                .map(|mut image| image.texture(ui.ctx(), snapshot.style, &snapshot.name))
                .or(texture);
            paint(ui, &snapshot, motion, scale, alpha, focused, texture);
            let clicked = response.clicked();
            let close_requested = ui.input(|input| input.viewport().close_requested());
            let dismiss_input = close_requested
                || ui.input(|input| {
                    input.key_pressed(egui::Key::Escape)
                        || (focused
                            && (input.key_pressed(egui::Key::Enter)
                                || input.key_pressed(egui::Key::Space)))
                });
            if clicked || dismiss_input {
                dismiss.store(true, Ordering::Relaxed);
                if close_requested {
                    ui.ctx()
                        .send_viewport_cmd(egui::ViewportCommand::CancelClose);
                }
                ui.ctx().request_repaint_of(egui::ViewportId::ROOT);
            }
        });
        if age.is_zero() || starts_closing || changed {
            ctx.request_repaint_of(id);
        }
        ctx.request_repaint_after(wake);
    }
}

fn builder(ctx: &egui::Context) -> egui::ViewportBuilder {
    let width = ctx
        .input(|input| input.viewport().monitor_size)
        .map_or(VIEWPORT_WIDTH, |size| size.x);
    egui::ViewportBuilder::default()
        .with_title("Conexión de audífonos")
        .with_inner_size([VIEWPORT_WIDTH, VIEWPORT_HEIGHT])
        .with_position(Pos2::new(((width - VIEWPORT_WIDTH) / 2.0).max(0.0), 14.0))
        .with_decorations(false)
        .with_transparent(true)
        .with_always_on_top()
        .with_resizable(false)
        .with_active(false)
        .with_taskbar(false)
}

fn paint(
    ui: &mut Ui,
    snapshot: &Snapshot,
    motion: f32,
    scale: f32,
    alpha: f32,
    focused: bool,
    texture: Option<egui::TextureId>,
) {
    let scale = scale * LAYOUT_SCALE;
    let painter = ui.painter();
    let center = ui.max_rect().center();
    let point = |x, y| center + egui::vec2(x - 160.0, y - 100.0) * scale;
    let fade = |color: Color32| color.gamma_multiply(alpha);
    let palette = theme::pal();
    let panel = Rect::from_center_size(center, Vec2::new(310.0, 190.0) * scale);
    painter.rect(
        panel,
        CornerRadius::same((22.0 * LAYOUT_SCALE).round() as u8),
        fade(palette.surface),
        if focused {
            Stroke::new(2.0 * LAYOUT_SCALE, fade(palette.text))
        } else {
            Stroke::new(LAYOUT_SCALE, fade(palette.muted))
        },
        StrokeKind::Inside,
    );

    if let Some(texture) = texture {
        painter.image(
            texture,
            Rect::from_center_size(point(160.0, 65.0 - 6.0 * motion), Vec2::splat(80.0 * scale)),
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            fade(palette.text),
        );
    } else {
        let (case_width, case_height, rounding, shell) = match snapshot.style {
            DeviceProfile::Pods => (87.0, 29.0, 11, Color32::from_gray(225)),
            DeviceProfile::Replica => (79.0, 33.0, 8, Color32::from_gray(195)),
            DeviceProfile::Redmi => (66.0, 34.0, 15, Color32::from_gray(208)),
            DeviceProfile::Generic | DeviceProfile::Headphones | DeviceProfile::Baseus => {
                (76.0, 29.0, 9, Color32::from_gray(145))
            }
        };
        let motion = if snapshot.lid_open == Some(false) {
            0.0
        } else {
            motion
        };
        for sign in [-1.0_f32, 1.0] {
            let lift = 14.0 * motion;
            let bud = point(160.0 + sign * 16.0, 53.0 - lift);
            painter.circle_filled(bud, 8.5 * scale, fade(shell));
            painter.line_segment(
                [bud, bud + egui::vec2(0.0, 17.0 * scale)],
                Stroke::new(7.0 * scale, fade(shell)),
            );
            let hinge = point(160.0 + sign * case_width * 0.5, 59.0);
            let angle = motion * std::f32::consts::FRAC_PI_6;
            let edge =
                hinge + egui::vec2(-sign * angle.cos(), -angle.sin()) * (case_width * 0.5 * scale);
            let top = egui::vec2(0.0, -9.0 * scale);
            painter.add(egui::Shape::convex_polygon(
                vec![hinge, edge, edge + top, hinge + top],
                fade(shell),
                Stroke::NONE,
            ));
        }
        let case = Rect::from_center_size(
            point(160.0, 72.0),
            Vec2::new(case_width, case_height) * scale,
        );
        painter.rect_filled(
            case,
            CornerRadius::same((rounding as f32 * LAYOUT_SCALE).round() as u8),
            fade(shell),
        );
        painter.circle_filled(
            point(160.0, 76.0),
            2.0 * scale,
            fade(Color32::from_gray(40)),
        );
    }

    // Fixed text sizes: scaling fonts per frame grows the shared glyph atlas and keeps ~7 MB after close.
    let font = theme::ui(16.0 * LAYOUT_SCALE);
    let name = egui::WidgetText::from(snapshot.name.as_str()).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        272.0 * scale,
        font,
    );
    painter.galley(
        point(160.0, 103.0) - egui::vec2(name.size().x * 0.5, 0.0),
        name,
        fade(palette.text),
    );
    painter.text(
        point(160.0, 132.0),
        Align2::CENTER_CENTER,
        snapshot.anc.map_or("Conectado", AncMode::label),
        theme::ui(12.0 * LAYOUT_SCALE),
        fade(palette.text),
    );
    let count = snapshot.readings.iter().flatten().count();
    if count == 0 {
        return;
    }
    let width = 268.0 / count as f32;
    let readings = ["Nivel", "Izquierdo", "Derecho", "Estuche"]
        .into_iter()
        .zip(snapshot.readings)
        .filter_map(|(label, level)| level.map(|level| (label, level)));
    for (index, (label, level)) in readings.enumerate() {
        let x = 26.0 + width * index as f32;
        painter.text(
            point(x + width * 0.5, 152.0),
            Align2::CENTER_CENTER,
            label,
            theme::ui(9.0),
            fade(Color32::from_gray(235)),
        );
        painter.text(
            point(x + width * 0.5, 167.0),
            Align2::CENTER_CENTER,
            format!("{level}%"),
            theme::mono_medium(13.0 * LAYOUT_SCALE),
            fade(Color32::WHITE),
        );
        let track = Rect::from_min_size(
            point(x + 4.0, 179.0),
            Vec2::new((width - 8.0) * scale, 4.0 * scale),
        );
        painter.rect_filled(track, CornerRadius::same(2), fade(palette.track));
        let fill = Rect::from_min_size(
            track.min,
            Vec2::new(track.width() * f32::from(level) / 100.0, track.height()),
        );
        painter.rect_filled(fill, CornerRadius::same(2), fade(palette.accent));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_without_battery_opens_and_late_reading_keeps_open_time() {
        let ctx = egui::Context::default();
        let mut island = Island::default();
        let start = Instant::now();
        let mut snapshot = Snapshot {
            name: "Audio".into(),
            style: DeviceProfile::Generic,
            readings: [None; 4],
            anc: None,
            lid_open: None,
        };
        island.show(start, snapshot.clone());
        assert!(island.is_active());
        snapshot.readings[0] = Some(74);
        let mut frame = ctx.run_ui(egui::RawInput::default(), |_| {
            island.draw(&ctx, start + Duration::from_secs(2), Some(snapshot.clone()));
        });
        frame.textures_delta.clear();
        let active = island.active.as_ref().unwrap();
        assert_eq!(active.opened, start);
        assert_eq!(active.snapshot.readings[0], Some(74));
        let mut frame = ctx.run_ui(egui::RawInput::default(), |_| {
            island.draw(&ctx, start + Duration::from_secs(3), None);
        });
        frame.textures_delta.clear();
        assert!(island.active.as_ref().unwrap().closing.is_some());
    }

    #[test]
    fn closes_after_hold_and_leaves_no_viewport() {
        let ctx = egui::Context::default();
        let mut island = Island::default();
        let start = Instant::now();
        let snapshot = Snapshot {
            name: "Prueba".to_owned(),
            style: DeviceProfile::Generic,
            readings: [Some(50), None, None, None],
            anc: None,
            lid_open: Some(true),
        };
        island.show(start, snapshot.clone());
        assert!(island.is_active());

        let mut first = ctx.run_ui(egui::RawInput::default(), |_| {
            island.draw(&ctx, start, Some(snapshot.clone()));
        });
        first.textures_delta.clear();
        assert!(island.active.is_some());

        let hold_end = start + spring::OPEN + Duration::from_secs(2);
        let mut before = ctx.run_ui(egui::RawInput::default(), |_| {
            island.draw(
                &ctx,
                hold_end - Duration::from_millis(1),
                Some(snapshot.clone()),
            );
        });
        before.textures_delta.clear();
        assert!(island.active.as_ref().unwrap().closing.is_none());
        let mut held = ctx.run_ui(egui::RawInput::default(), |_| {
            island.draw(&ctx, hold_end, Some(snapshot.clone()));
        });
        held.textures_delta.clear();
        assert!(island
            .active
            .as_ref()
            .is_some_and(|active| active.closing.is_some()));

        let close_end = hold_end + spring::CLOSE;
        let mut closing = ctx.run_ui(egui::RawInput::default(), |_| {
            island.draw(&ctx, close_end, None);
        });
        closing.textures_delta.clear();
        assert!(island.active.is_none());

        let mut idle = ctx.run_ui(egui::RawInput::default(), |_| {
            island.draw(&ctx, close_end + Duration::from_secs(10), None);
        });
        idle.textures_delta.clear();
        let id = egui::ViewportId::from_hash_of("headphones-connection-island");
        assert!(!idle.viewport_output.contains_key(&id));
        let mut idle_again = ctx.run_ui(egui::RawInput::default(), |_| {
            island.draw(&ctx, close_end + Duration::from_secs(10), None);
        });
        idle_again.textures_delta.clear();
        assert!(!idle_again.viewport_output.contains_key(&id));
        assert!(!ctx.has_requested_repaint());
    }
}
