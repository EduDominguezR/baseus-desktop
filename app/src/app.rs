use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use baseus_transport::{Event, Request, Worker};
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, Id, Layout, Margin, Pos2, Rect, RichText, Stroke,
    TextureHandle, Ui, Vec2,
};
use headphone_driver_api::{
    AncLevelRange, AncMode, BatteryReading, Capabilities, DeviceEvent, DriverRegistry, EqIcon,
    Request as DriverRequest,
};

use crate::icons;
use crate::settings::{self, Settings};
use crate::theme;
use crate::tray::TrayHandle;
use crate::widgets;

/// How the radio is doing, as far as the UI knows.
#[derive(Clone, PartialEq)]
enum Conn {
    Scanning,
    Connected,
    NotFound,
    Disconnected,
    Failed(String),
}

#[derive(Clone, Copy, Default)]
struct Battery {
    global: Option<BatteryReading>,
    lid_open: Option<bool>,
    left: Option<BatteryReading>,
    right: Option<BatteryReading>,
    case: Option<BatteryReading>,
    case_charging: bool,
}

/// One animated gauge, in segments (0 to 10).
#[derive(Clone, Copy)]
struct BarAnim {
    to: f32,
    rate: f32,
    until: Instant,
}

/// The UI's optimistic EQ choice wins for 1 s, except when the device confirms it.
fn eq_event_allowed(incoming: u8, guard: Option<(u8, Instant)>, now: Instant) -> bool {
    guard.is_none_or(|(selected, until)| now >= until || incoming == selected)
}

/// Timed wake-ups only make sense while there is a window to paint.
fn should_schedule_wake(hidden: bool, minimized: bool) -> bool {
    !hidden && !minimized
}

pub struct BaseusApp {
    worker: Worker,
    registry: Arc<DriverRegistry>,
    queue: Arc<Mutex<VecDeque<Event>>>,
    conn: Conn,
    /// Driver that connected and the stable key of the device instance.
    driver_id: String,
    device_key: Option<String>,
    #[cfg(any(feature = "device-images", feature = "pop-island"))]
    device_address: Option<u64>,
    windows_audio: Option<(headphone_driver_api::DeviceInfo, bool)>,
    control_online: bool,
    /// Model name and capabilities of the driver that connected.
    model: String,
    capabilities: Capabilities,
    restores_settings: bool,
    battery: Battery,
    /// `None` until the device reports a mode.
    anc: Option<AncMode>,
    /// Firmware strength byte: the source of truth. The percentage is derived.
    level_byte: u8,
    /// Sonoma's sliding ANC pill position, in option index units.
    anc_pill: f32,
    eq: u8,
    /// Optimistic EQ selection stays authoritative for a short window.
    eq_guard: Option<(u8, Instant)>,
    /// `None` until the device reports the switch position.
    game: Option<bool>,
    autostart: bool,
    settings: Settings,
    /// The saved ANC/EQ/game state has been pushed for this connection.
    settings_restored: bool,
    pending_style: Option<theme::Style>,
    toast: Option<(String, Instant)>,
    find_confirm: bool,
    /// `Some(deadline)` while the UI should show the tone as playing. The worker
    /// owns the real 8 s timer and the off command.
    find_until: Option<Instant>,
    pending_level: Option<Instant>,
    low_battery_notified: [bool; 2],
    /// When the last battery or case frame arrived.
    battery_updated: Option<Instant>,
    /// Lit segments, 0 to 10, one per gauge (left, right, case).
    battery_lit: [f32; 3],
    battery_anim: [Option<BarAnim>; 3],
    battery_seen: [bool; 3],
    /// Cached age label, rebuilt only when the displayed second changes.
    last_battery_text: String,
    last_battery_second: u64,
    #[cfg(feature = "pop-island")]
    island: crate::island::Island,
    #[cfg(any(feature = "device-images", feature = "pop-island"))]
    audio_family: baseus_transport::AudioFamily,
    #[cfg(feature = "device-images")]
    device_image: crate::device_images::DeviceImage,
    #[cfg(feature = "pop-island")]
    island_notice: Option<(String, crate::island::Snapshot)>,
    #[cfg(feature = "pop-island")]
    island_pending: Option<Instant>,
    #[cfg(feature = "pop-island")]
    connection_alerts: Arc<AtomicBool>,
    /// Device has not acknowledged the last ANC/EQ write yet.
    sync_until: Option<Instant>,
    /// Equalizer row split: 0 = left card wide, 1 = right card wide, 0.5 = even.
    eq_shift: Vec<f32>,
    grain: TextureHandle,
    quit: Arc<AtomicBool>,
    tray: Option<TrayHandle>,
    debug: bool,
    frame_started: Option<Instant>,
    slow_frames: u16,
    hidden: Arc<AtomicBool>,
    minimized: bool,
    _bridge: std::thread::JoinHandle<()>,
}

/// Starts the radio thread. The mock is a development aid: release builds are
/// compiled without the feature and always talk to real hardware.
fn start_worker(
    mock: Option<&str>,
    events: tokio::sync::mpsc::UnboundedSender<Event>,
    registry: Arc<DriverRegistry>,
    start_hidden: bool,
) -> Worker {
    #[cfg(feature = "mock")]
    if let Some(profile) = mock {
        return baseus_transport::spawn_mock(events, registry, profile);
    }
    #[cfg(not(feature = "mock"))]
    let _ = (mock, registry.clone());

    // Keep a sender for the failure path: spawn_real consumes its own.
    let fallback = events.clone();
    match Worker::spawn_real(events, registry, start_hidden) {
        Ok(worker) => worker,
        Err(error) => Worker::spawn_failed(fallback, error.to_string()),
    }
}

impl BaseusApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        mock: Option<&str>,
        start_hidden: bool,
        debug: bool,
    ) -> Self {
        let settings = settings::load();
        crate::custom_window_border("Audífonos");
        theme::set_style(settings.style);
        theme::install_fonts(&cc.egui_ctx);
        theme::apply_style(&cc.egui_ctx);
        cc.egui_ctx.set_zoom_factor(1.0);

        let registry = crate::drivers::registry();
        let (events_tx, mut events_rx) = tokio::sync::mpsc::unbounded_channel();

        // The radio thread never touches egui. A tiny bridge moves events into a
        // queue and asks for a repaint, which is the only cross-thread wake-up.
        let queue = Arc::new(Mutex::new(VecDeque::new()));
        let bridge_queue = Arc::clone(&queue);
        let bridge_ctx = cc.egui_ctx.clone();
        let bridge = std::thread::Builder::new()
            .name("baseus-bridge".to_owned())
            .spawn(move || {
                while let Some(event) = events_rx.blocking_recv() {
                    if let Ok(mut queue) = bridge_queue.lock() {
                        queue.push_back(event);
                    }
                    bridge_ctx.request_repaint();
                }
            });
        let bridge = match bridge {
            Ok(handle) => handle,
            Err(error) => {
                crate::fatal(&format!("No se pudo iniciar el puente de eventos: {error}"))
            }
        };

        let quit = Arc::new(AtomicBool::new(false));
        let hidden = Arc::new(AtomicBool::new(start_hidden));
        let tray_hidden = Arc::clone(&hidden);
        let open_ctx = cc.egui_ctx.clone();
        let quit_ctx = cc.egui_ctx.clone();
        let quit_flag = Arc::clone(&quit);
        #[cfg(feature = "pop-island")]
        let connection_alerts = Arc::new(AtomicBool::new(settings.connection_alerts));
        let tray = crate::tray::spawn(
            move || {
                tray_hidden.store(false, Ordering::Relaxed);
                open_ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                open_ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                open_ctx.request_repaint();
            },
            move || {
                quit_flag.store(true, Ordering::SeqCst);
                quit_ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                quit_ctx.request_repaint();
            },
            #[cfg(feature = "pop-island")]
            Arc::clone(&connection_alerts),
            #[cfg(feature = "pop-island")]
            {
                let ctx = cc.egui_ctx.clone();
                move || ctx.request_repaint()
            },
        );

        let autostart = crate::autostart::is_enabled();
        let first_driver = registry.drivers().next();
        let driver_id = first_driver
            .map(|driver| driver.id().to_owned())
            .unwrap_or_default();
        let model = first_driver
            .map(|driver| driver.model().to_owned())
            .unwrap_or_else(|| "Audífonos".to_owned());
        let capabilities = first_driver
            .map(|driver| driver.capabilities())
            .unwrap_or_default();
        let restores_settings = first_driver.is_some_and(|driver| driver.restores_settings());
        let device = settings.device(None, &driver_id);
        let saved_anc = supported_anc(&capabilities, anc_from_byte(device.anc_mode));
        let saved_eq = supported_eq(&capabilities, device.eq_preset);
        let saved_level = clamp_level(device.anc_level, capabilities.anc_level);
        let saved_game = device.game_mode && capabilities.game_mode;

        if start_hidden && tray.is_none() {
            // Hiding without a tray icon would leave the app unreachable.
            cc.egui_ctx
                .send_viewport_cmd(egui::ViewportCommand::Visible(true));
            hidden.store(false, Ordering::Relaxed);
        }
        let worker = start_worker(
            mock,
            events_tx,
            Arc::clone(&registry),
            hidden.load(Ordering::Relaxed),
        );

        let grain = widgets::grain(&cc.egui_ctx);
        let anc_pill = anc_pill_index(&capabilities, saved_anc);
        Self {
            worker,
            registry,
            queue,
            conn: Conn::Scanning,
            driver_id,
            device_key: None,
            #[cfg(any(feature = "device-images", feature = "pop-island"))]
            device_address: None,
            windows_audio: None,
            control_online: false,
            model,
            capabilities,
            restores_settings,
            battery: Battery::default(),
            anc: Some(saved_anc),
            level_byte: saved_level,
            anc_pill,
            eq: saved_eq,
            eq_guard: None,
            game: Some(saved_game),
            autostart,
            settings,
            settings_restored: false,
            pending_style: None,
            toast: None,
            find_confirm: false,
            find_until: None,
            pending_level: None,
            low_battery_notified: [false; 2],
            battery_updated: None,
            battery_lit: [0.0; 3],
            battery_anim: [None; 3],
            battery_seen: [false; 3],
            last_battery_text: String::new(),
            last_battery_second: u64::MAX,
            #[cfg(feature = "pop-island")]
            island: Default::default(),
            #[cfg(any(feature = "device-images", feature = "pop-island"))]
            audio_family: baseus_transport::AudioFamily::Standard,
            #[cfg(feature = "device-images")]
            device_image: Default::default(),
            #[cfg(feature = "pop-island")]
            island_notice: None,
            #[cfg(feature = "pop-island")]
            island_pending: None,
            #[cfg(feature = "pop-island")]
            connection_alerts,
            sync_until: None,
            eq_shift: vec![0.0, 0.5],
            grain,
            quit,
            tray,
            debug,
            frame_started: None,
            slow_frames: 0,
            hidden,
            minimized: false,
            _bridge: bridge,
        }
    }

    fn send(&self, request: DriverRequest) {
        self.worker.request(Request::Send(request));
    }

    fn push_anc(&mut self) {
        let Some(mode) = self.anc else {
            return;
        };
        self.send_anc(mode);
    }

    fn select_anc(&mut self, mode: AncMode) {
        if self.restores_settings {
            self.anc = Some(mode);
            self.remember_anc(mode);
        }
        self.send_anc(mode);
    }

    fn send_anc(&mut self, mode: AncMode) {
        self.send(DriverRequest::SetAnc {
            mode,
            level: self.capabilities.anc_level.map(|_| self.level_byte),
        });
        self.mark_sync();
    }

    fn mark_sync(&mut self) {
        self.sync_until = Some(Instant::now() + Duration::from_secs(2));
    }

    fn show_toast(&mut self, text: impl Into<String>) {
        self.toast = Some((text.into(), Instant::now()));
    }

    fn persist(&mut self) {
        if settings::save(&self.settings).is_err() {
            self.show_toast("No pude guardar los ajustes.");
        }
    }

    fn update_device(&mut self, change: impl FnOnce(&mut settings::DeviceSettings) -> bool) {
        let key = self.device_key.clone();
        let driver = self.driver_id.clone();
        let changed = {
            let entry = self.settings.device_mut(key.as_deref(), &driver);
            change(entry)
        };
        if changed {
            self.persist();
        }
    }

    fn remember_anc(&mut self, mode: AncMode) {
        let byte = anc_to_byte(mode);
        self.update_device(|device| {
            if device.anc_mode != byte {
                device.anc_mode = byte;
                true
            } else {
                false
            }
        });
    }

    fn remember_eq(&mut self, preset: u8) {
        self.update_device(|device| {
            if device.eq_preset != preset {
                device.eq_preset = preset;
                true
            } else {
                false
            }
        });
    }

    fn remember_game(&mut self, on: bool) {
        self.update_device(|device| {
            if device.game_mode != on {
                device.game_mode = on;
                true
            } else {
                false
            }
        });
    }

    fn remember_level(&mut self) {
        let level = self.level_byte;
        self.update_device(|device| {
            if device.anc_level != level {
                device.anc_level = level;
                true
            } else {
                false
            }
        });
    }

    fn start_find(&mut self) {
        self.worker
            .request(Request::FindFor(Duration::from_secs(8)));
        self.find_until = Some(Instant::now() + Duration::from_secs(8));
    }

    fn stop_find(&mut self) {
        self.worker.request(Request::StopFind);
        if self.find_until.take().is_some() {
            self.show_toast("Tono detenido.");
        }
    }

    #[cfg(feature = "pop-island")]
    fn set_connection_alerts(&mut self, enabled: bool) {
        self.settings.connection_alerts = enabled;
        if !enabled {
            self.island_pending = None;
            self.island_notice = None;
        }
        self.persist();
    }

    #[cfg(feature = "pop-island")]
    fn queue_island(
        &mut self,
        key: String,
        name: String,
        family: baseus_transport::AudioFamily,
        battery: Option<u8>,
        anc: Option<AncMode>,
        headphones: bool,
    ) {
        use crate::device_profile::DeviceProfile;
        use crate::island::Snapshot;
        if !self.settings.connection_alerts
            || self.island_pending.is_some()
            || self.island.is_active()
        {
            return;
        }
        self.island_notice = Some((
            key,
            Snapshot {
                style: DeviceProfile::from_connection(family, "", &name, headphones),
                name,
                readings: [battery, None, None, None],
                anc,
                lid_open: None,
            },
        ));
        self.island_pending = Some(Instant::now() + Duration::from_millis(1500));
    }

    #[cfg(feature = "pop-island")]
    fn drive_island(&mut self, ctx: &egui::Context, now: Instant) {
        use crate::island::Snapshot;

        if self.island_pending.is_none() && !self.island.is_active() {
            return;
        }

        let mut readings = [
            self.battery.global,
            self.battery.left,
            self.battery.right,
            self.battery.case,
        ]
        .map(|reading| reading.and_then(BatteryReading::percent));
        if readings[1..].iter().any(Option::is_some) {
            readings[0] = None;
        }
        let anc = self
            .anc
            .filter(|mode| self.capabilities.modes().contains(mode));
        let current = (self.conn == Conn::Connected).then(|| Snapshot {
            name: self.model.clone(),
            style: self.device_profile(),
            readings,
            anc,
            lid_open: self.battery.lid_open,
        });
        if let Some((key, notice)) = &mut self.island_notice {
            if self.device_key.as_ref() == Some(key) {
                if let Some(current) = &current {
                    notice.readings = current.readings;
                    notice.anc = current.anc;
                    notice.lid_open = current.lid_open;
                    if current.style != crate::device_profile::DeviceProfile::Generic
                        || !self.driver_id.is_empty()
                    {
                        notice.style = current.style;
                    }
                }
            }
        }
        let snapshot = self
            .island_notice
            .as_ref()
            .map(|(_, snapshot)| snapshot.clone());
        if let Some(deadline) = self.island_pending {
            let ready = snapshot
                .as_ref()
                .is_some_and(|s| s.readings.iter().any(Option::is_some));
            if now >= deadline || ready {
                self.island_pending = None;
                if let Some(snapshot) = &snapshot {
                    self.island.show(now, snapshot.clone());
                }
            } else {
                ctx.request_repaint_after(deadline - now);
            }
        }
        self.island.draw(ctx, now, snapshot);
    }

    fn check_low_battery(&mut self, side: &str, index: usize, percent: u8) {
        match low_battery_action(percent, self.low_battery_notified[index]) {
            LowBattery::Rearm => self.low_battery_notified[index] = false,
            LowBattery::Notify => {
                self.low_battery_notified[index] = true;
                if !self.settings.low_battery_alerts {
                    return;
                }
                if let Some(tray) = &self.tray {
                    tray.notify(
                        "Batería baja",
                        &format!("{side}: {percent}%. Cárgalos cuando puedas."),
                    );
                }
            }
            LowBattery::Nothing => {}
        }
    }

    fn drain_events(&mut self, ctx: &egui::Context) {
        let queue = Arc::clone(&self.queue);
        let mut queue = match queue.lock() {
            Ok(queue) => queue,
            Err(_) => return,
        };
        while let Some(event) = queue.pop_front() {
            self.apply(event, ctx);
        }
    }

    fn apply(&mut self, event: Event, ctx: &egui::Context) {
        match event {
            Event::DeviceConnected {
                name,
                address,
                family,
                battery,
                anc_mode,
                headphones,
                ..
            } => {
                #[cfg(feature = "pop-island")]
                self.queue_island(
                    format!("{address:012x}"),
                    name,
                    family,
                    battery,
                    anc_mode,
                    headphones,
                );
                #[cfg(not(feature = "pop-island"))]
                let _ = (name, address, family, battery, anc_mode, headphones);
            }
            Event::DeviceDisconnected(address) => {
                #[cfg(feature = "pop-island")]
                if self
                    .island_notice
                    .as_ref()
                    .is_some_and(|(key, _)| key == &format!("{address:012x}"))
                {
                    self.island_notice = None;
                    self.island_pending = None;
                }
                let _ = address;
            }
            Event::WindowsAudio(info) => {
                let had_windows_audio = self.windows_audio.is_some();
                self.windows_audio = info;
                if !self.control_online {
                    if let Some((info, _)) = self.windows_audio.clone() {
                        let family = baseus_transport::AudioFamily::classify(&info);
                        self.show_audio(info, family);
                    } else if had_windows_audio {
                        self.conn = Conn::Disconnected;
                        self.reset_device_state();
                    }
                }
            }
            Event::Scanning => {
                if self.windows_audio.is_none() {
                    self.conn = Conn::Scanning;
                }
            }
            Event::Connected(info) => {
                self.reset_device_state();
                self.control_online = true;
                self.conn = Conn::Connected;
                self.low_battery_notified = [false; 2];
                self.device_key = Some(info.key());
                #[cfg(any(feature = "device-images", feature = "pop-island"))]
                {
                    self.device_address = info.address;
                }
                if let Some(driver) = self.registry.resolve(&info) {
                    self.driver_id = driver.id().to_owned();
                    self.model = if driver.requires_response() {
                        info.name.unwrap_or_else(|| driver.model().to_owned())
                    } else {
                        driver.model().to_owned()
                    };
                    self.capabilities = driver.capabilities();
                    self.restores_settings = driver.restores_settings();
                }
                let device = self
                    .settings
                    .device(self.device_key.as_deref(), &self.driver_id);
                self.anc = self
                    .restores_settings
                    .then(|| supported_anc(&self.capabilities, anc_from_byte(device.anc_mode)));
                self.level_byte = clamp_level(device.anc_level, self.capabilities.anc_level);
                self.eq = supported_eq(&self.capabilities, device.eq_preset);
                self.game = self
                    .restores_settings
                    .then_some(device.game_mode && self.capabilities.game_mode);
                self.settings_restored = false;
            }
            Event::AudioConnected(info, family) => {
                self.control_online = false;
                self.show_audio(info, family);
            }
            Event::NotFound => {
                self.control_unavailable(Conn::NotFound);
            }
            Event::Disconnected => {
                self.control_unavailable(Conn::Disconnected);
            }
            Event::Failed(message) => {
                self.control_unavailable(Conn::Failed(message));
            }
            Event::Device(device) => match device {
                DeviceEvent::GlobalBattery(level) => {
                    self.capabilities.battery.get_or_insert_default().global = true;
                    self.battery.global = Some(BatteryReading::Percent(level));
                    self.battery_updated = Some(Instant::now());
                }
                DeviceEvent::LidOpen(open) => {
                    self.battery.lid_open = Some(open);
                }
                DeviceEvent::AncControl(enabled) => {
                    self.capabilities.anc_modes = enabled.then(|| AncMode::UI_MODES.to_vec());
                    if !enabled {
                        self.anc = None;
                        self.sync_until = None;
                    }
                }
                DeviceEvent::Battery { left, right } => {
                    if !self.restores_settings && (left.is_some() || right.is_some()) {
                        let caps = self.capabilities.battery.get_or_insert_default();
                        caps.left |= left.is_some();
                        caps.right |= right.is_some();
                    }
                    let now = Instant::now();
                    self.battery.left = left;
                    self.battery.right = right;
                    self.animate_bar(0, lit_for(left));
                    self.animate_bar(1, lit_for(right));
                    self.battery_updated = Some(now);
                    if let Some(BatteryReading::Percent(percent)) = left {
                        self.check_low_battery("Izquierdo", 0, percent);
                    }
                    if let Some(BatteryReading::Percent(percent)) = right {
                        self.check_low_battery("Derecho", 1, percent);
                    }
                    if self.restores_settings && !self.settings_restored {
                        let device = self
                            .settings
                            .device(self.device_key.as_deref(), &self.driver_id);
                        let mode =
                            supported_anc(&self.capabilities, anc_from_byte(device.anc_mode));
                        let level = clamp_level(device.anc_level, self.capabilities.anc_level);
                        let eq = supported_eq(&self.capabilities, device.eq_preset);
                        let game = device.game_mode && self.capabilities.game_mode;
                        self.anc = Some(mode);
                        self.level_byte = level;
                        self.eq = eq;
                        self.game = Some(game);
                        if !self.capabilities.modes().is_empty() {
                            self.send(DriverRequest::SetAnc {
                                mode,
                                level: Some(level),
                            });
                        }
                        if !self.capabilities.presets().is_empty() {
                            self.send(DriverRequest::SetEq(eq));
                        }
                        if self.capabilities.game_mode {
                            self.send(DriverRequest::SetGameMode(game));
                        }
                        self.settings_restored = true;
                        ctx.request_repaint();
                    }
                }
                DeviceEvent::Case { level, charging } => {
                    if !self.restores_settings && level.is_some() {
                        let caps = self.capabilities.battery.get_or_insert_default();
                        caps.case = true;
                        caps.case_charging |= charging.is_some();
                    }
                    let now = Instant::now();
                    self.battery.case = level;
                    if let Some(charging) = charging {
                        self.battery.case_charging = charging;
                    }
                    self.animate_bar(2, lit_for(level));
                    self.battery_updated = Some(now);
                }
                DeviceEvent::Anc(mode) => {
                    self.anc = Some(mode);
                    self.sync_until = None;
                    if mode.is_ui_mode() && (self.settings_restored || !self.restores_settings) {
                        self.remember_anc(mode);
                    }
                }
                DeviceEvent::GameMode(on) => {
                    self.game = Some(on);
                    if self.settings_restored {
                        self.remember_game(on);
                    }
                }
                DeviceEvent::Eq(id) => {
                    let now = Instant::now();
                    if self.eq_guard.is_some_and(|(_, until)| now >= until) {
                        self.eq_guard = None;
                    }
                    if eq_event_allowed(id, self.eq_guard, now) {
                        self.eq = id;
                        self.sync_until = None;
                        if self.settings_restored {
                            self.remember_eq(id);
                        }
                    }
                }
                DeviceEvent::Identity(_) => {}
            },
        }
    }

    fn animate_bar(&mut self, index: usize, target: f32) {
        let first = !self.battery_seen[index];
        self.battery_seen[index] = true;
        self.battery_anim[index] = Some(BarAnim {
            to: target,
            rate: if first { 5.0 } else { 18.0 },
            until: Instant::now()
                + if first {
                    Duration::from_millis(600)
                } else {
                    Duration::from_millis(150)
                },
        });
    }

    fn control_unavailable(&mut self, status: Conn) {
        let was_online = std::mem::replace(&mut self.control_online, false);
        if let Some((info, _)) = self.windows_audio.clone() {
            if was_online || self.conn != Conn::Connected {
                let family = baseus_transport::AudioFamily::classify(&info);
                self.show_audio(info, family);
            }
        } else {
            self.conn = status;
            self.reset_device_state();
        }
    }

    fn show_audio(
        &mut self,
        info: headphone_driver_api::DeviceInfo,
        _family: baseus_transport::AudioFamily,
    ) {
        let key = info.key();
        if self.conn == Conn::Connected
            && self.driver_id.is_empty()
            && self.device_key.as_ref() == Some(&key)
        {
            return;
        }
        self.reset_device_state();
        #[cfg(any(feature = "device-images", feature = "pop-island"))]
        {
            self.audio_family = _family;
            self.device_address = info.address;
        }
        self.conn = Conn::Connected;
        self.driver_id.clear();
        self.device_key = Some(key);
        self.model = info
            .name
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "Audífonos Bluetooth".to_owned());
        self.capabilities = Capabilities::default();
        self.restores_settings = false;
    }

    /// Nothing about the device is known once the link is gone.
    fn reset_device_state(&mut self) {
        self.battery = Battery::default();
        self.anc = None;
        self.game = None;
        self.eq_guard = None;
        self.find_until = None;
        self.battery_updated = None;
        self.battery_lit = [0.0; 3];
        self.battery_anim = [None; 3];
        self.last_battery_text.clear();
        self.last_battery_second = u64::MAX;
        #[cfg(any(feature = "device-images", feature = "pop-island"))]
        {
            self.audio_family = baseus_transport::AudioFamily::Standard;
        }
        #[cfg(feature = "device-images")]
        {
            self.device_image = Default::default();
        }
        self.settings_restored = false;
        self.sync_until = None;
    }

    fn handle_close(&mut self, ctx: &egui::Context) {
        let requested = ctx.input(|input| input.viewport().close_requested());
        if requested && !self.quit.load(Ordering::SeqCst) && self.settings.minimize_to_tray {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            self.hidden.store(true, Ordering::Relaxed);
        }
    }

    fn title_bar(&mut self, ctx: &egui::Context, ui: &mut Ui, full: Rect) {
        if theme::is_sonoma() {
            self.title_bar_sonoma(ctx, ui, full);
            return;
        }
        let bar = Rect::from_min_size(
            full.min,
            Vec2::new(full.width(), theme::metrics().title_bar),
        );
        let painter = ui.painter().clone();
        painter.rect_filled(bar, 0.0, theme::pal().bg);
        painter.hline(
            bar.x_range(),
            bar.bottom() - 0.5,
            Stroke::new(1.0, theme::pal().border),
        );
        painter.text(
            egui::pos2(bar.left() + 15.0, bar.center().y),
            Align2::CENTER_CENTER,
            icons::HEADPHONES,
            theme::icon(14.0),
            theme::pal().accent,
        );
        widgets::caps(
            ui,
            egui::pos2(bar.left() + 28.0, bar.center().y),
            "Audífonos",
            11.0,
            theme::pal().text,
            Align2::LEFT_CENTER,
        );

        let close = Rect::from_min_size(
            egui::pos2(bar.right() - 38.0, bar.top() + 2.0),
            Vec2::new(36.0, bar.height() - 4.0),
        );
        let minimize = Rect::from_min_size(
            egui::pos2(bar.right() - 76.0, bar.top() + 2.0),
            Vec2::new(36.0, bar.height() - 4.0),
        );

        let drag = ui.interact(
            Rect::from_min_max(bar.min, egui::pos2(minimize.left(), bar.bottom())),
            Id::unique("title-drag"),
            egui::Sense::click_and_drag(),
        );
        let minimize_response =
            ui.interact(minimize, Id::unique("title-min"), egui::Sense::click());
        let close_response = ui.interact(close, Id::unique("title-close"), egui::Sense::click());
        minimize_response
            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Minimizar"));
        close_response
            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Cerrar"));

        if minimize_response.hovered() {
            painter.rect_filled(minimize, CornerRadius::same(4), theme::pal().raised);
        }
        if close_response.hovered() {
            painter.rect_filled(close, CornerRadius::same(4), theme::pal().red);
        }
        painter.text(
            minimize.center(),
            Align2::CENTER_CENTER,
            icons::MINUS,
            theme::icon_bold(12.0),
            theme::pal().muted,
        );
        painter.text(
            close.center(),
            Align2::CENTER_CENTER,
            icons::X,
            theme::icon_bold(12.0),
            if close_response.hovered() {
                theme::pal().on_accent
            } else {
                theme::pal().muted
            },
        );
        widgets::focus_ring(ui, &minimize_response, minimize, 4);
        widgets::focus_ring(ui, &close_response, close, 4);

        let enter = |response: &egui::Response| {
            response.has_focus()
                && ui.input(|input| {
                    input.key_pressed(egui::Key::Enter) || input.key_pressed(egui::Key::Space)
                })
        };
        if minimize_response.clicked() || enter(&minimize_response) {
            self.minimized = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        }
        if close_response.clicked() || enter(&close_response) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if drag.drag_started() {
            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
    }

    fn title_bar_sonoma(&mut self, ctx: &egui::Context, ui: &mut Ui, full: Rect) {
        let bar = Rect::from_min_size(
            full.min,
            Vec2::new(full.width(), theme::metrics().title_bar),
        );
        let painter = ui.painter().clone();
        let title = "Audífonos";
        painter.text(
            bar.center(),
            Align2::CENTER_CENTER,
            title,
            theme::ui(12.0),
            theme::pal().muted,
        );

        let centers = [
            egui::pos2(bar.left() + 22.0, bar.center().y),
            egui::pos2(bar.left() + 44.0, bar.center().y),
            egui::pos2(bar.left() + 66.0, bar.center().y),
        ];
        let group = Rect::from_min_max(
            egui::pos2(centers[0].x - 8.0, centers[0].y - 8.0),
            egui::pos2(centers[2].x + 8.0, centers[2].y + 8.0),
        );
        let group_hovered = ui
            .ctx()
            .pointer_hover_pos()
            .is_some_and(|pos| group.contains(pos));

        let close_rect = Rect::from_center_size(centers[0], Vec2::splat(22.0));
        let min_rect = Rect::from_center_size(centers[1], Vec2::splat(22.0));
        let drag = ui.interact(
            Rect::from_min_max(egui::pos2(group.right(), bar.top()), bar.max),
            Id::unique("sonoma-title-drag"),
            egui::Sense::click_and_drag(),
        );
        let close = ui.interact(close_rect, Id::unique("sonoma-close"), egui::Sense::click());
        let minimize = ui.interact(min_rect, Id::unique("sonoma-min"), egui::Sense::click());
        close.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Cerrar"));
        minimize.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Minimizar"));

        let red = Color32::from_rgb(0xFF, 0x5F, 0x57);
        let yellow = Color32::from_rgb(0xFE, 0xBC, 0x2E);
        let green = Color32::from_rgb(0x28, 0xC8, 0x40);
        painter.circle_filled(centers[0], 6.0, red);
        painter.circle_filled(centers[1], 6.0, yellow);
        painter.circle_filled(centers[2], 6.0, green.gamma_multiply(0.38));
        if group_hovered {
            painter.text(
                centers[0],
                Align2::CENTER_CENTER,
                icons::X,
                theme::icon_bold(8.0),
                Color32::from_rgb(0x5C, 0x00, 0x00),
            );
            painter.text(
                centers[1],
                Align2::CENTER_CENTER,
                icons::MINUS,
                theme::icon_bold(8.0),
                Color32::from_rgb(0x5C, 0x3A, 0x00),
            );
        }
        widgets::focus_ring(ui, &close, close_rect, 11);
        widgets::focus_ring(ui, &minimize, min_rect, 11);

        let enter = |response: &egui::Response| {
            response.has_focus()
                && ui.input(|input| {
                    input.key_pressed(egui::Key::Enter) || input.key_pressed(egui::Key::Space)
                })
        };
        if close.clicked() || enter(&close) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if minimize.clicked() || enter(&minimize) {
            self.minimized = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        }
        if drag.drag_started()
            && !group.contains(ui.ctx().pointer_interact_pos().unwrap_or(Pos2::ZERO))
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
    }

    fn header(&mut self, ui: &mut Ui) {
        if theme::is_sonoma() {
            let (rect, _) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), 40.0), egui::Sense::hover());
            let painter = ui.painter();
            let inset = self.header_icon(ui, rect.right_center());
            let name = egui::WidgetText::from(self.model.as_str()).into_galley(
                ui,
                Some(egui::TextWrapMode::Truncate),
                rect.width() - inset,
                theme::ui(18.0),
            );
            painter.galley(rect.left_top(), name, theme::pal().text);
            let chip = Rect::from_min_size(
                egui::pos2(rect.left(), rect.top() + 23.0),
                Vec2::new(108.0, 17.0),
            );
            self.status_chip_sonoma(ui, chip);
            return;
        }
        // Painted rather than laid out so the header keeps an exact height.
        let (rect, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 32.0), egui::Sense::hover());
        let painter = ui.painter();
        let inset = self.header_icon(ui, rect.right_center() - Vec2::new(112.0, 0.0));
        painter.text(
            rect.left_top(),
            Align2::LEFT_TOP,
            "Audífonos",
            theme::ui(17.0),
            theme::pal().text,
        );
        let name = egui::WidgetText::from(self.model.to_uppercase()).into_galley(
            ui,
            Some(egui::TextWrapMode::Truncate),
            rect.width() - 112.0 - inset,
            theme::body(11.0),
        );
        painter.galley(
            rect.left_top() + Vec2::new(0.0, 20.0),
            name,
            theme::pal().muted,
        );
        let chip = Rect::from_min_size(
            egui::pos2(rect.right() - 104.0, rect.center().y - 11.0),
            Vec2::new(104.0, 22.0),
        );
        self.status_chip(ui, chip);
    }

    fn header_icon(&mut self, ui: &Ui, right: Pos2) -> f32 {
        #[cfg(feature = "device-images")]
        if self.conn == Conn::Connected {
            let profile = self.device_profile();
            let id = self.device_image.texture(ui.ctx(), profile, &self.model);
            let rect = Rect::from_center_size(right - Vec2::new(13.0, 0.0), Vec2::splat(26.0));
            ui.painter().image(
                id,
                rect,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                theme::pal().text,
            );
            return 32.0;
        }
        let _ = (ui, right);
        0.0
    }

    #[cfg(any(feature = "device-images", feature = "pop-island"))]
    fn device_profile(&self) -> crate::device_profile::DeviceProfile {
        let headphones = self
            .windows_audio
            .as_ref()
            .is_some_and(|(info, headphones)| {
                *headphones && info.address.is_some() && info.address == self.device_address
            });
        crate::device_profile::DeviceProfile::from_connection(
            self.audio_family,
            &self.driver_id,
            &self.model,
            headphones,
        )
    }

    fn status_chip(&self, ui: &Ui, rect: Rect) {
        let (label, color) = match &self.conn {
            Conn::Scanning => ("BUSCANDO", theme::pal().muted),
            Conn::Connected => ("CONECTADO", theme::pal().accent),
            Conn::Disconnected => ("RECONECTANDO", theme::pal().muted),
            Conn::NotFound | Conn::Failed(_) => ("SIN CONEXIÓN", theme::pal().red),
        };
        let painter = ui.painter();
        painter.rect_filled(rect, CornerRadius::same(2), theme::pal().raised);
        painter.rect_stroke(
            rect,
            CornerRadius::same(2),
            Stroke::new(1.0, theme::pal().border),
            egui::StrokeKind::Inside,
        );
        painter.circle_filled(egui::pos2(rect.left() + 9.0, rect.center().y), 2.5, color);
        painter.text(
            egui::pos2(rect.left() + 16.0, rect.center().y),
            Align2::LEFT_CENTER,
            label,
            theme::mono(11.0),
            if matches!(self.conn, Conn::Connected) {
                theme::pal().text
            } else {
                theme::pal().muted
            },
        );
    }

    fn status_chip_sonoma(&self, ui: &Ui, rect: Rect) {
        let syncing = matches!(self.conn, Conn::Connected)
            && (self.pending_level.is_some()
                || self.sync_until.is_some_and(|until| Instant::now() < until));
        let (label, color) = match &self.conn {
            Conn::Scanning => ("Buscando", theme::pal().muted),
            Conn::Connected => ("Conectado", theme::pal().green),
            Conn::Disconnected => ("Reconectando", theme::pal().muted),
            Conn::NotFound | Conn::Failed(_) => ("Sin conexión", theme::pal().red),
        };
        let painter = ui.painter();
        painter.rect_filled(
            rect,
            CornerRadius::same(9),
            Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 26),
        );
        painter.rect_stroke(
            rect,
            CornerRadius::same(9),
            Stroke::new(
                1.0,
                Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 80),
            ),
            egui::StrokeKind::Inside,
        );
        painter.circle_filled(egui::pos2(rect.left() + 10.0, rect.center().y), 3.0, color);
        painter.text(
            egui::pos2(rect.left() + 19.0, rect.center().y),
            Align2::LEFT_CENTER,
            label,
            theme::ui(11.5),
            if matches!(self.conn, Conn::Connected) {
                theme::pal().text
            } else {
                color
            },
        );
        if syncing {
            let time = ui.input(|input| input.time) as f32;
            let pulse = 0.35 + 0.65 * (0.5 + 0.5 * (time * 7.0).sin());
            painter.circle_filled(
                egui::pos2(rect.right() - 9.0, rect.center().y),
                2.5,
                theme::pal().accent.gamma_multiply(pulse),
            );
        }
    }

    fn status_screen(&mut self, ui: &mut Ui) {
        let (title, body, tone): (&str, String, Color32) = match &self.conn {
            Conn::Scanning => (
                "Buscando tus audífonos",
                "Ábrelos, mantenlos cerca y revisa que el Bluetooth esté encendido.".to_owned(),
                theme::pal().accent,
            ),
            Conn::NotFound => (
                "No los encontré",
                "Revisa que estén encendidos y que otro equipo no esté conectado a ellos."
                    .to_owned(),
                theme::pal().red,
            ),
            Conn::Disconnected => (
                "Se perdió la conexión",
                "Se alejaron o se apagaron. Lo intento otra vez en unos segundos.".to_owned(),
                theme::pal().muted,
            ),
            Conn::Failed(message) => ("No pude conectar", message.clone(), theme::pal().red),
            Conn::Connected => return,
        };

        widgets::card(ui, |ui| {
            ui.horizontal(|ui| {
                if matches!(self.conn, Conn::Scanning) {
                    ui.add(egui::Spinner::new().size(20.0).color(tone));
                } else {
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(20.0), egui::Sense::hover());
                    ui.painter().circle_filled(rect.center(), 9.0, tone);
                }
                ui.add_space(4.0);
                ui.label(RichText::new(title).size(16.0).color(theme::pal().text));
            });
            ui.add_space(8.0);
            ui.label(RichText::new(body).size(13.0).color(theme::pal().muted));
            ui.add_space(16.0);

            let scanning = matches!(self.conn, Conn::Scanning);
            let (label, kind) = if scanning {
                ("Buscando...", widgets::Kind::Secondary)
            } else {
                ("Buscar de nuevo", widgets::Kind::Primary)
            };
            if widgets::wide_button(ui, label, Vec2::new(ui.available_width(), 44.0), kind)
                && !scanning
            {
                self.conn = Conn::Scanning;
                self.worker.request(Request::Rescan);
            }

            if matches!(self.conn, Conn::NotFound | Conn::Failed(_)) {
                ui.add_space(8.0);
                if widgets::wide_button(
                    ui,
                    "Revisar Bluetooth en Windows",
                    Vec2::new(ui.available_width(), 44.0),
                    widgets::Kind::Secondary,
                ) {
                    open_bluetooth_settings();
                }
            }
        });
    }

    fn battery_row(&self, ui: &mut Ui) {
        let battery = self.capabilities.battery.unwrap_or_default();
        if battery.global && !(battery.left || battery.right || battery.case) {
            widgets::battery_tile(
                ui,
                ui.available_width(),
                "Nivel",
                self.battery.global,
                false,
                true,
                lit_for(self.battery.global),
            );
            return;
        }
        let show_left = battery.left;
        let show_right = battery.right;
        let show_case = battery.case;
        let count = usize::from(show_left) + usize::from(show_right) + usize::from(show_case);
        if count == 0 {
            return;
        }
        let width = (ui.available_width() - 8.0 * (count as f32 - 1.0)) / count as f32;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if show_left {
                widgets::battery_tile(
                    ui,
                    width,
                    "Izquierdo",
                    self.battery.left,
                    false,
                    true,
                    self.battery_lit[0],
                );
            }
            if show_right {
                widgets::battery_tile(
                    ui,
                    width,
                    "Derecho",
                    self.battery.right,
                    false,
                    true,
                    self.battery_lit[1],
                );
            }
            if show_case {
                widgets::battery_tile(
                    ui,
                    width,
                    "Estuche",
                    self.battery.case,
                    self.battery.case_charging,
                    false,
                    self.battery_lit[2],
                );
            }
        });
    }

    fn battery_card(&mut self, ui: &mut Ui) {
        let updated = self.battery_updated;
        let meta = updated.map(|updated| {
            let seconds = updated.elapsed().as_secs();
            if seconds != self.last_battery_second {
                self.last_battery_second = seconds;
                self.last_battery_text = if seconds < 60 {
                    format!("hace {seconds} s")
                } else {
                    format!("hace {} min", seconds / 60)
                };
            }
            self.last_battery_text.clone()
        });
        if theme::is_sonoma() {
            self.battery_row(ui);
            let (row, _) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), 13.0), egui::Sense::hover());
            if let Some(meta) = meta {
                ui.painter().text(
                    row.right_center(),
                    Align2::RIGHT_CENTER,
                    format!("Actualizado {meta}"),
                    theme::ui(11.5),
                    theme::pal().muted,
                );
            }
            return;
        }
        widgets::card(ui, |ui| {
            widgets::section(ui, "Batería", meta.as_deref());
            ui.add_space(3.0);
            self.battery_row(ui);
        });
    }

    fn anc_card(&mut self, ui: &mut Ui) {
        if theme::is_sonoma() {
            self.anc_card_sonoma(ui);
            return;
        }
        let modes = ui_anc_modes(&self.capabilities);
        if modes.is_empty() {
            return;
        }
        let range = self.capabilities.anc_level;
        widgets::card(ui, |ui| {
            // No invented state: until the device answers, the card says so and
            // no mode button is lit.
            widgets::section(
                ui,
                "Cancelación de ruido",
                if self.anc.is_none() {
                    Some("Sin datos aún")
                } else {
                    None
                },
            );
            ui.add_space(3.0);
            let gap = 8.0;
            let width =
                (ui.available_width() - gap * (modes.len() as f32 - 1.0)) / modes.len() as f32;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for mode in modes.iter().copied() {
                    let selected = self.anc == Some(mode);
                    if anc_button(ui, width, anc_icon(mode), mode.label(), selected) {
                        self.select_anc(mode);
                        ui.ctx().request_repaint();
                    }
                }
            });
            if let Some(range) = range {
                ui.add_space(3.0);
                // The row is always present so the card never changes height; it
                // only lights up for noise cancellation.
                let enabled = self.anc == Some(AncMode::NoiseCancelling);
                let dimmed = theme::pal().muted.gamma_multiply(0.7);
                ui.horizontal(|ui| {
                    let (label_rect, _) =
                        ui.allocate_exact_size(Vec2::new(82.0, 24.0), egui::Sense::hover());
                    widgets::caps(
                        ui,
                        label_rect.left_center(),
                        "Intensidad",
                        11.0,
                        if enabled { theme::pal().muted } else { dimmed },
                        Align2::LEFT_CENTER,
                    );
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let value_width = 34.0;
                    let slider_width = (ui.available_width() - value_width - 6.0).max(90.0);
                    let mut percent = percent_from_byte(self.level_byte, range);
                    let response = ui
                        .allocate_ui_with_layout(
                            Vec2::new(slider_width, 24.0),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.set_width(slider_width);
                                widgets::level_slider(ui, &mut percent, enabled)
                            },
                        )
                        .inner;
                    if response.changed() {
                        self.level_byte = byte_from_percent(percent, range);
                        self.pending_level = Some(Instant::now());
                    }
                    let shown = percent_from_byte(self.level_byte, range);
                    ui.label(
                        RichText::new(format!("{shown}%"))
                            .font(theme::mono(12.0))
                            .color(if enabled { theme::pal().accent } else { dimmed }),
                    );
                });
            }
        });
    }

    fn anc_card_sonoma(&mut self, ui: &mut Ui) {
        let modes = ui_anc_modes(&self.capabilities);
        if modes.is_empty() {
            return;
        }
        let labels: Vec<&str> = modes.iter().map(|mode| mode.label()).collect();
        let range = self.capabilities.anc_level;
        widgets::card(ui, |ui| {
            let (head, _) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), 14.0), egui::Sense::hover());
            widgets::caps(
                ui,
                head.left_center(),
                "Cancelación de ruido",
                11.0,
                theme::pal().muted,
                Align2::LEFT_CENTER,
            );
            if self.anc == Some(AncMode::NoiseCancelling) {
                ui.painter().text(
                    head.right_center(),
                    Align2::RIGHT_CENTER,
                    "Cancelación activa",
                    theme::ui(11.5),
                    theme::pal().accent_sound,
                );
            }
            ui.add_space(6.0);
            let selected = self
                .anc
                .and_then(|mode| modes.iter().position(|candidate| *candidate == mode));
            let chosen = widgets::segmented(
                ui,
                Id::unique("anc-sonoma"),
                &labels,
                selected,
                self.anc_pill,
                Vec2::new(ui.available_width(), 32.0),
            );
            if let Some(index) = chosen {
                self.select_anc(modes[index]);
                ui.ctx().request_repaint();
            }

            if let Some(range) = range {
                ui.add_space(8.0);
                let enabled = self.anc == Some(AncMode::NoiseCancelling);
                let dimmed = theme::pal().muted.gamma_multiply(0.7);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let (label, _) =
                        ui.allocate_exact_size(Vec2::new(66.0, 28.0), egui::Sense::hover());
                    ui.painter().text(
                        label.left_center(),
                        Align2::LEFT_CENTER,
                        "Intensidad",
                        theme::ui(12.0),
                        if enabled { theme::pal().muted } else { dimmed },
                    );
                    let value_width = 36.0;
                    let slider_width = (ui.available_width() - value_width - 4.0).max(90.0);
                    let mut percent = percent_from_byte(self.level_byte, range);
                    let response = ui
                        .allocate_ui_with_layout(
                            Vec2::new(slider_width, 28.0),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.set_width(slider_width);
                                widgets::level_slider(ui, &mut percent, enabled)
                            },
                        )
                        .inner;
                    if response.changed() {
                        self.level_byte = byte_from_percent(percent, range);
                        self.pending_level = Some(Instant::now());
                    }
                    let shown = percent_from_byte(self.level_byte, range);
                    ui.painter().text(
                        egui::pos2(ui.max_rect().right(), label.center().y),
                        Align2::RIGHT_CENTER,
                        format!("{shown}%"),
                        theme::ui(12.0),
                        if enabled { theme::pal().text } else { dimmed },
                    );
                });
            }
        });
    }

    fn eq_card(&mut self, ui: &mut Ui) {
        let sonoma = theme::is_sonoma();
        let presets = self.capabilities.presets().to_vec();
        if presets.is_empty() {
            return;
        }
        let selected_name = presets
            .iter()
            .find(|preset| preset.id == self.eq)
            .map(|preset| preset.name.to_owned());
        let rows = presets.len().div_ceil(2);
        if self.eq_shift.len() < rows {
            self.eq_shift.resize(rows, 0.5);
        }
        widgets::card(ui, |ui| {
            if sonoma {
                widgets::section(ui, "Perfil de sonido (EQ)", selected_name.as_deref());
            } else {
                widgets::section(ui, "Ecualizador", None);
            }
            ui.add_space(if sonoma { 4.0 } else { 3.0 });
            let gap = 8.0;
            let base = ui.available_width() - gap;
            let narrow = base / 2.12;
            let wide = base - narrow;
            for row in 0..rows {
                if row > 0 {
                    ui.add_space(if sonoma { 4.0 } else { 3.0 });
                }
                let shift = if sonoma {
                    0.5
                } else {
                    self.eq_shift.get(row).copied().unwrap_or(0.5)
                };
                let left_width = narrow + (wide - narrow) * (1.0 - shift);
                let right_width = base - left_width;
                let start = row * 2;
                let pair = &presets[start..(start + 2).min(presets.len())];
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for (slot, preset) in pair.iter().enumerate() {
                        let width = if pair.len() == 1 {
                            base
                        } else if slot == 0 {
                            left_width
                        } else {
                            right_width
                        };
                        let selected = self.eq == preset.id;
                        if widgets::eq_choice(
                            ui,
                            preset.name,
                            preset.hint,
                            eq_icon(preset.icon),
                            &preset.curve,
                            selected,
                            Vec2::new(width, if sonoma { 37.0 } else { 39.0 }),
                        ) {
                            self.eq = preset.id;
                            self.remember_eq(preset.id);
                            self.eq_guard =
                                Some((preset.id, Instant::now() + Duration::from_secs(1)));
                            self.send(DriverRequest::SetEq(preset.id));
                            self.mark_sync();
                            ui.ctx().request_repaint();
                        }
                    }
                });
            }
        });
    }

    fn actions_card(&mut self, ui: &mut Ui) {
        if theme::is_sonoma() {
            self.actions_card_sonoma(ui);
            return;
        }
        let game_mode = self.capabilities.game_mode;
        let find_buds = self.capabilities.find_buds;
        if !game_mode && !find_buds {
            return;
        }
        widgets::card(ui, |ui| {
            if game_mode {
                let game_hint = if self.game.is_some() {
                    Some("Menos latencia")
                } else {
                    Some("Sin datos aún")
                };
                if let Some(next) = widgets::toggle_row(
                    ui,
                    Id::unique("game"),
                    "Modo juego",
                    self.game.unwrap_or(false),
                    game_hint,
                ) {
                    self.game = Some(next);
                    self.remember_game(next);
                    self.send(DriverRequest::SetGameMode(next));
                    ui.ctx().request_repaint();
                }
                if find_buds {
                    ui.add_space(3.0);
                }
            }

            if find_buds {
                let playing = self.find_until.is_some();
                let label = if playing {
                    "Detener el tono"
                } else {
                    "Encontrar mis audífonos"
                };
                let kind = if playing {
                    widgets::Kind::Tonal
                } else {
                    widgets::Kind::Secondary
                };
                if widgets::wide_button(ui, label, Vec2::new(ui.available_width(), 36.0), kind) {
                    if playing {
                        self.stop_find();
                    } else {
                        self.find_confirm = true;
                    }
                }
            }
        });
    }

    fn actions_card_sonoma(&mut self, ui: &mut Ui) {
        let game_mode = self.capabilities.game_mode;
        let find_buds = self.capabilities.find_buds;
        if !game_mode && !find_buds {
            return;
        }
        widgets::card(ui, |ui| {
            if game_mode {
                let row =
                    Rect::from_min_size(ui.cursor().min, Vec2::new(ui.available_width(), 47.0));
                let response = ui.interact(row, Id::unique("game-sonoma"), egui::Sense::click());
                let on = self.game.unwrap_or(false);
                response.widget_info(|| {
                    egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, "Modo juego")
                });
                let painter = ui.painter();
                let box_rect = Rect::from_center_size(
                    egui::pos2(row.left() + 18.0, row.center().y),
                    Vec2::splat(32.0),
                );
                painter.rect_filled(
                    box_rect,
                    CornerRadius::same(9),
                    if on {
                        theme::pal().accent.gamma_multiply(0.18)
                    } else {
                        theme::pal().track
                    },
                );
                painter.text(
                    box_rect.center(),
                    Align2::CENTER_CENTER,
                    icons::GAME_CONTROLLER,
                    theme::icon(17.0),
                    if on {
                        theme::pal().accent
                    } else {
                        theme::pal().muted
                    },
                );
                painter.text(
                    egui::pos2(row.left() + 41.0, row.center().y - 7.0),
                    Align2::LEFT_BOTTOM,
                    "Modo juego",
                    theme::ui(13.0),
                    theme::pal().text,
                );
                painter.text(
                    egui::pos2(row.left() + 41.0, row.center().y + 6.0),
                    Align2::LEFT_TOP,
                    if self.game.is_some() {
                        "Menos latencia"
                    } else {
                        "Sin datos aún"
                    },
                    theme::ui(11.5),
                    theme::pal().muted,
                );
                let switch = Rect::from_min_size(
                    egui::pos2(row.right() - 44.0, row.center().y - 13.0),
                    Vec2::new(44.0, 26.0),
                );
                painter.rect_filled(
                    switch,
                    CornerRadius::same(13),
                    if on {
                        theme::pal().accent
                    } else {
                        theme::pal().track
                    },
                );
                painter.rect_stroke(
                    switch,
                    CornerRadius::same(13),
                    Stroke::new(1.0, Color32::from_white_alpha(18)),
                    egui::StrokeKind::Inside,
                );
                let thumb = egui::pos2(
                    if on {
                        switch.right() - 14.0
                    } else {
                        switch.left() + 14.0
                    },
                    switch.center().y,
                );
                painter.circle_filled(
                    thumb + Vec2::new(0.0, 0.5),
                    11.0,
                    Color32::from_black_alpha(50),
                );
                painter.circle_filled(thumb, 10.0, Color32::WHITE);
                widgets::focus_ring(ui, &response, row, 12);
                let activated = response.clicked()
                    || (response.has_focus()
                        && ui.input(|input| {
                            input.key_pressed(egui::Key::Enter)
                                || input.key_pressed(egui::Key::Space)
                        }));
                if activated {
                    self.game = Some(!on);
                    self.remember_game(!on);
                    self.send(DriverRequest::SetGameMode(!on));
                    ui.ctx().request_repaint();
                }
                ui.allocate_rect(row, egui::Sense::hover());
                if find_buds {
                    ui.add_space(4.0);
                }
            }

            if find_buds {
                let playing = self.find_until.is_some();
                let label = if playing {
                    "Detener el tono"
                } else {
                    "Encontrar mis audífonos"
                };
                let kind = if playing {
                    widgets::Kind::Tonal
                } else {
                    widgets::Kind::Secondary
                };
                if widgets::wide_button(ui, label, Vec2::new(ui.available_width(), 36.0), kind) {
                    if playing {
                        self.stop_find();
                    } else {
                        self.find_confirm = true;
                    }
                }
            }
        });
    }

    fn settings_card(&mut self, ui: &mut Ui) {
        widgets::card(ui, |ui| {
            let index = match self.settings.style {
                theme::Style::HiFi => 0,
                theme::Style::Sonoma => 1,
            };
            let row_height = if theme::is_sonoma() { 28.0 } else { 30.0 };
            let mut chosen = None;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                let (rect, _) = ui.allocate_exact_size(
                    Vec2::new((ui.available_width() - 140.0).max(0.0), row_height),
                    egui::Sense::hover(),
                );
                ui.painter().text(
                    rect.left_center(),
                    Align2::LEFT_CENTER,
                    "Estilo",
                    theme::ui(12.5),
                    theme::pal().text,
                );
                ui.allocate_ui_with_layout(
                    Vec2::new(140.0, row_height),
                    Layout::right_to_left(Align::Center),
                    |ui| {
                        ui.set_width(140.0);
                        chosen = widgets::segmented(
                            ui,
                            Id::unique("style"),
                            &["Hi-Fi", "Sonoma"],
                            Some(index),
                            index as f32,
                            Vec2::new(140.0, 24.0),
                        );
                    },
                );
            });
            if let Some(next) = chosen {
                let style = if next == 0 {
                    theme::Style::HiFi
                } else {
                    theme::Style::Sonoma
                };
                if style != self.settings.style {
                    self.settings.style = style;
                    self.persist();
                    self.pending_style = Some(style);
                    ui.ctx().request_repaint();
                }
            }
            if let Some(next) = widgets::toggle_row(
                ui,
                Id::unique("autostart"),
                "Iniciar con Windows",
                self.autostart,
                None,
            ) {
                match crate::autostart::set_enabled(next) {
                    Ok(()) => {
                        self.autostart = next;
                        ui.ctx().request_repaint();
                    }
                    Err(_) => self.show_toast("No pude cambiar el inicio automático."),
                }
            }
            if let Some(next) = widgets::toggle_row(
                ui,
                Id::unique("tray"),
                "Minimizar a la bandeja",
                self.settings.minimize_to_tray,
                None,
            ) {
                self.settings.minimize_to_tray = next;
                self.persist();
                ui.ctx().request_repaint();
            }
            if let Some(next) = widgets::toggle_row(
                ui,
                Id::unique("low-battery"),
                "Aviso de batería baja",
                self.settings.low_battery_alerts,
                None,
            ) {
                self.settings.low_battery_alerts = next;
                self.persist();
                ui.ctx().request_repaint();
            }
        });
    }

    fn toast_overlay(&self, ctx: &egui::Context) {
        let Some((text, started)) = &self.toast else {
            return;
        };
        let elapsed = started.elapsed().as_secs_f32();
        let opacity = if elapsed > 3.85 {
            (1.0 - (elapsed - 3.85) / 0.15).clamp(0.0, 1.0)
        } else {
            1.0
        };
        egui::Area::new(Id::unique("toast"))
            .anchor(Align2::CENTER_BOTTOM, Vec2::new(0.0, -12.0))
            .interactable(false)
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                ui.set_opacity(opacity);
                egui::Frame::default()
                    .fill(theme::pal().raised)
                    .stroke(Stroke::new(1.0, theme::pal().border))
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.label(RichText::new(text).size(12.5).color(theme::pal().text));
                    });
            });
    }

    fn find_modal(&mut self, ctx: &egui::Context) {
        if !self.find_confirm {
            return;
        }
        let mut close = false;
        let modal = egui::Modal::new(Id::unique("find-modal"))
            .frame(
                egui::Frame::default()
                    .fill(theme::pal().surface)
                    .stroke(Stroke::new(1.0, theme::pal().border))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::same(16)),
            )
            .show(ctx, |ui| {
                ui.set_width(292.0);
                ui.label(
                    RichText::new("Encontrar mis audífonos")
                        .font(theme::ui(16.0))
                        .color(theme::pal().text),
                );
                ui.add_space(6.0);
                ui.label(
                    RichText::new(
                        "Los audífonos sonarán unos segundos. Si están en el estuche, ábrelo primero.",
                    )
                    .size(12.5)
                    .color(theme::pal().muted),
                );
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if widgets::wide_button(
                        ui,
                        "Cancelar",
                        Vec2::new(128.0, 40.0),
                        widgets::Kind::Secondary,
                    ) {
                        close = true;
                    }
                    if widgets::wide_button(
                        ui,
                        "Reproducir tono",
                        Vec2::new(156.0, 40.0),
                        widgets::Kind::Primary,
                    ) {
                        self.start_find();
                        close = true;
                    }
                });
            });
        if modal.should_close() {
            close = true;
        }
        if close {
            self.find_confirm = false;
        }
    }
}

impl eframe::App for BaseusApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.debug {
            self.frame_started = Some(Instant::now());
        }
        if let Some(style) = self.pending_style.take() {
            theme::set_style(style);
            theme::apply_style(ctx);
            ctx.request_repaint();
        }
        let minimized = ctx
            .input(|input| input.viewport().minimized)
            .unwrap_or(false);
        let was_minimized = self.minimized;
        self.minimized = minimized;
        if was_minimized && !minimized && !self.hidden.load(Ordering::Relaxed) {
            ctx.request_repaint();
        }
        #[cfg(feature = "pop-island")]
        {
            let enabled = self.connection_alerts.load(Ordering::Relaxed);
            if enabled != self.settings.connection_alerts {
                self.set_connection_alerts(enabled);
            }
        }
        self.drain_events(ctx);

        let now = Instant::now();
        let dt = ctx.input(|input| input.stable_dt).clamp(0.0001, 0.1);
        let k = 1.0 - (-dt * 18.0).exp();
        let mut wake: Option<Duration> = None;

        // Battery gauges approach their target with a frame-rate independent curve.
        for index in 0..3 {
            if let Some(anim) = self.battery_anim[index] {
                let delta = anim.to - self.battery_lit[index];
                if delta.abs() <= 0.001 || now >= anim.until {
                    self.battery_lit[index] = anim.to;
                    self.battery_anim[index] = None;
                } else {
                    self.battery_lit[index] += delta * (1.0 - (-dt * anim.rate).exp());
                    wake = Some(Duration::from_millis(16));
                }
            }
        }

        // Equalizer cards swap width over ~150 ms.
        let preset_pairs: Vec<(u8, Option<u8>)> = self
            .capabilities
            .presets()
            .chunks(2)
            .map(|pair| (pair[0].id, pair.get(1).map(|preset| preset.id)))
            .collect();
        if self.eq_shift.len() < preset_pairs.len() {
            self.eq_shift.resize(preset_pairs.len(), 0.5);
        }
        for (row, (left, right)) in preset_pairs.into_iter().enumerate() {
            let target = if self.eq == left {
                0.0
            } else if right == Some(self.eq) {
                1.0
            } else {
                0.5
            };
            let shift = &mut self.eq_shift[row];
            let delta = target - *shift;
            if delta.abs() > 0.004 && !theme::is_sonoma() {
                *shift += delta * k;
                wake = Some(Duration::from_millis(16));
            } else if !theme::is_sonoma() {
                *shift = target;
            }
        }

        // Sonoma's segmented pill slides in ~150 ms.
        let pill_target = self.anc.and_then(|mode| {
            ui_anc_modes(&self.capabilities)
                .iter()
                .position(|candidate| *candidate == mode)
                .map(|index| index as f32)
        });
        if let Some(target) = pill_target {
            let delta = target - self.anc_pill;
            if delta.abs() > 0.004 {
                self.anc_pill += delta * k;
                wake = Some(Duration::from_millis(16));
            } else {
                self.anc_pill = target;
            }
        }

        if let Some(until) = self.sync_until {
            if now >= until {
                self.sync_until = None;
            } else {
                wake = Some(match wake {
                    Some(current) => current.min(Duration::from_millis(60)),
                    None => Duration::from_millis(60),
                });
            }
        }
        if let Some(started) = self.pending_level {
            if now.duration_since(started) >= Duration::from_millis(160) {
                self.pending_level = None;
                self.remember_level();
                self.push_anc();
            } else {
                wake = Some(match wake {
                    Some(current) => current.min(Duration::from_millis(60)),
                    None => Duration::from_millis(60),
                });
            }
        }
        if let Some(deadline) = self.find_until {
            // The transport stops the tone on its own; this only clears the label.
            if now >= deadline {
                self.find_until = None;
            } else {
                wake = Some(match wake {
                    Some(current) => current.min(Duration::from_millis(60)),
                    None => Duration::from_millis(60),
                });
            }
        }
        if let Some((_, started)) = &self.toast {
            if now.duration_since(*started) >= Duration::from_secs(4) {
                self.toast = None;
            } else {
                wake = Some(match wake {
                    Some(current) => current.min(Duration::from_millis(60)),
                    None => Duration::from_millis(60),
                });
            }
        }
        // The "hace X s" note only needs one wake per second, and only while a
        // battery reading is on screen.
        if self.battery_updated.is_some() && self.conn == Conn::Connected {
            let elapsed = self
                .battery_updated
                .map(|updated| updated.elapsed().as_secs_f32())
                .unwrap_or(0.0);
            let next_second = (1.0 - elapsed.fract()).clamp(0.08, 1.0);
            wake = Some(match wake {
                Some(current) => current.min(Duration::from_secs_f32(next_second)),
                None => Duration::from_secs_f32(next_second),
            });
        }
        #[cfg(feature = "pop-island")]
        self.drive_island(ctx, now);
        if let Some(wake) = wake {
            if should_schedule_wake(self.hidden.load(Ordering::Relaxed), self.minimized) {
                ctx.request_repaint_after(wake);
            }
        }

        self.handle_close(ctx);
        self.worker
            .set_background(self.hidden.load(Ordering::Relaxed) || self.minimized);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let full = ui.max_rect();
        let sonoma = theme::is_sonoma();
        if sonoma {
            ui.painter()
                .rect_filled(full.shrink(0.5), CornerRadius::same(14), theme::pal().bg);
        } else {
            ui.painter().rect_filled(full, 0.0, theme::pal().bg);
            widgets::paint_grain(ui, &self.grain, full);
        }
        let ctx = ui.ctx().clone();
        self.title_bar(&ctx, ui, full);

        let content = Rect::from_min_max(
            Pos2::new(
                full.left() + 14.0,
                full.top() + theme::metrics().title_bar + 4.0,
            ),
            Pos2::new(full.right() - 14.0, full.bottom() - 4.0),
        );

        let gap = if sonoma { 4.0 } else { 2.0 };
        let _inner = ui
            .scope_builder(egui::UiBuilder::new().max_rect(content), |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.set_width(content.width());
                self.header(ui);
                ui.add_space(if sonoma { 4.0 } else { 2.0 });
                if self.conn == Conn::Connected {
                    let mut painted = false;
                    if self.capabilities.battery.is_some() {
                        self.battery_card(ui);
                        painted = true;
                    }
                    if !ui_anc_modes(&self.capabilities).is_empty() {
                        if painted {
                            ui.add_space(gap);
                        }
                        self.anc_card(ui);
                        painted = true;
                    }
                    if !self.capabilities.presets().is_empty() {
                        if painted {
                            ui.add_space(gap);
                        }
                        self.eq_card(ui);
                        painted = true;
                    }
                    if self.capabilities.game_mode || self.capabilities.find_buds {
                        if painted {
                            ui.add_space(gap);
                        }
                        self.actions_card(ui);
                        painted = true;
                    }
                    if painted {
                        ui.add_space(gap);
                    }
                    if !self.driver_id.is_empty() {
                        self.settings_card(ui);
                    }
                } else {
                    self.status_screen(ui);
                }
            })
            .response;

        ui.painter().rect_stroke(
            full.shrink(0.5),
            CornerRadius::same(if sonoma { 14 } else { 0 }),
            Stroke::new(1.0, theme::pal().border),
            egui::StrokeKind::Inside,
        );

        self.toast_overlay(&ctx);
        self.find_modal(&ctx);

        if self.debug {
            if let Some(started) = self.frame_started {
                let millis = started.elapsed().as_secs_f32() * 1000.0;
                if millis > 20.0 && self.slow_frames < 200 {
                    self.slow_frames += 1;
                    baseus_transport::debug::note(&format!("update {millis:.1} ms"));
                }
            }
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        crate::hide_main_window();
        // Ask the worker to silence the tone and give it a moment to write the
        // off command before the process goes away.
        self.worker.request(Request::StopFind);
        std::thread::sleep(Duration::from_millis(150));
        if let Some(tray) = &self.tray {
            tray.remove();
        }
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        // Sonoma and the connection island paint rounded corners over transparency.
        [0.0, 0.0, 0.0, 0.0]
    }
}

fn eq_icon(icon: EqIcon) -> &'static str {
    match icon {
        EqIcon::Bars => icons::EQUALIZER,
        EqIcon::Wave => icons::WAVE_SINE,
        EqIcon::Microphone => icons::MICROPHONE,
        EqIcon::Sparkle => icons::SPARKLE,
    }
}

fn lit_for(level: Option<BatteryReading>) -> f32 {
    level
        .and_then(|level| level.percent())
        .map(|percent| f32::from(percent) / 10.0)
        .unwrap_or(0.0)
}

/// One noise-control mode: icon on top, label below, amber when selected.
fn anc_button(ui: &mut Ui, width: f32, icon: &str, label: &str, selected: bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 36.0), egui::Sense::click());
    response
        .widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, selected, label));

    let hovered = response.hovered();
    let (fill, border, fg) = if selected {
        (
            theme::pal().accent,
            theme::pal().accent,
            theme::pal().on_accent,
        )
    } else if hovered {
        (
            theme::pal().raised_hover,
            theme::pal().accent,
            theme::pal().text,
        )
    } else {
        (theme::pal().raised, theme::pal().border, theme::pal().text)
    };
    let painter = ui.painter();
    painter.rect_filled(
        rect,
        CornerRadius::same(theme::metrics().radius_small),
        fill,
    );
    painter.rect_stroke(
        rect,
        CornerRadius::same(theme::metrics().radius_small),
        Stroke::new(1.0, border),
        egui::StrokeKind::Inside,
    );
    painter.text(
        egui::pos2(rect.center().x, rect.top() + 5.0),
        Align2::CENTER_TOP,
        icon,
        theme::icon_bold(14.0),
        if selected {
            theme::pal().on_accent
        } else {
            theme::pal().muted
        },
    );
    painter.text(
        egui::pos2(rect.center().x, rect.top() + 19.0),
        Align2::CENTER_TOP,
        label,
        theme::ui(12.0),
        fg,
    );

    widgets::focus_ring(ui, &response, rect, theme::metrics().radius_small);
    let keyboard = response.has_focus()
        && ui.input(|input| {
            input.key_pressed(egui::Key::Enter) || input.key_pressed(egui::Key::Space)
        });
    response.clicked() || keyboard
}

/// The three modes the UI paints, in display order, limited to what the
/// connected driver supports.
fn ui_anc_modes(capabilities: &Capabilities) -> Vec<AncMode> {
    AncMode::UI_MODES
        .iter()
        .copied()
        .filter(|mode| capabilities.modes().contains(mode))
        .collect()
}

fn anc_icon(mode: AncMode) -> &'static str {
    match mode {
        AncMode::Off => icons::SPEAKER_SLASH,
        AncMode::NoiseCancelling => icons::HEADPHONES,
        AncMode::Transparency => icons::ARROWS_LEFT_RIGHT,
        AncMode::Adaptive | AncMode::Wind | AncMode::Custom(_) => icons::HEADPHONES,
    }
}

/// Maps the persisted wire byte back to a mode, ignoring unknown values.
fn anc_from_byte(byte: u8) -> AncMode {
    match byte {
        1 => AncMode::NoiseCancelling,
        2 => AncMode::Transparency,
        _ => AncMode::Off,
    }
}

/// Keeps persisted settings valid for the connected driver's capabilities.
fn anc_to_byte(mode: AncMode) -> u8 {
    match mode {
        AncMode::Off => 0,
        AncMode::NoiseCancelling => 1,
        AncMode::Transparency => 2,
        AncMode::Adaptive | AncMode::Wind | AncMode::Custom(_) => 0,
    }
}

fn supported_anc(capabilities: &Capabilities, wanted: AncMode) -> AncMode {
    if capabilities.modes().contains(&wanted) {
        return wanted;
    }
    capabilities
        .modes()
        .first()
        .copied()
        .unwrap_or(AncMode::Off)
}

fn supported_eq(capabilities: &Capabilities, wanted: u8) -> u8 {
    if capabilities
        .presets()
        .iter()
        .any(|preset| preset.id == wanted)
    {
        return wanted;
    }
    capabilities
        .presets()
        .first()
        .map(|preset| preset.id)
        .unwrap_or(wanted)
}

fn clamp_level(level: u8, range: Option<AncLevelRange>) -> u8 {
    match range {
        Some(range) => level.clamp(range.min, range.max),
        None => level,
    }
}

fn anc_pill_index(capabilities: &Capabilities, mode: AncMode) -> f32 {
    ui_anc_modes(capabilities)
        .iter()
        .position(|candidate| *candidate == mode)
        .map_or(0.0, |index| index as f32)
}

/// Rounded mapping from a 0..=100 slider value to the firmware's strength byte.
/// The result is never `0xFF`: that byte means "no strength" to the firmware.
fn byte_from_percent(percent: u8, range: AncLevelRange) -> u8 {
    let percent = percent.min(100) as u32;
    let span = (range.max - range.min) as u32;
    (range.min as u32 + (percent * span + 50) / 100) as u8
}

/// Rounded mapping from a firmware strength byte to a 0..=100 display value.
fn percent_from_byte(byte: u8, range: AncLevelRange) -> u8 {
    let byte = byte.clamp(range.min, range.max);
    let span = (range.max - range.min) as u32;
    if span == 0 {
        return 0;
    }
    (((byte - range.min) as u32 * 100 + span / 2) / span) as u8
}

/// What a battery reading should do to the "already warned" flag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LowBattery {
    /// Nothing to do.
    Nothing,
    /// Crossed the threshold: warn once.
    Notify,
    /// Recovered: allow a future warning.
    Rearm,
}

fn low_battery_action(percent: u8, already_warned: bool) -> LowBattery {
    if percent == 0 {
        // 0 % is what the device reports while charging or without a reading.
        return LowBattery::Nothing;
    }
    if percent > 20 {
        return LowBattery::Rearm;
    }
    if percent > 15 || already_warned {
        return LowBattery::Nothing;
    }
    LowBattery::Notify
}

#[cfg(windows)]
fn open_bluetooth_settings() {
    use windows::core::w;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            w!("ms-settings:bluetooth"),
            None,
            None,
            SW_SHOWNORMAL,
        );
    }
}

#[cfg(not(windows))]
fn open_bluetooth_settings() {}

#[cfg(test)]
mod tests {
    use super::*;

    const ANC_DEFAULT_LEVEL: u8 = 0x68;
    const ANC_MIN_LEVEL: u8 = 0x10;
    const ANC_MAX_LEVEL: u8 = 0xFE;

    fn baseus_range() -> AncLevelRange {
        AncLevelRange {
            min: ANC_MIN_LEVEL,
            max: ANC_MAX_LEVEL,
            default: ANC_DEFAULT_LEVEL,
        }
    }

    #[test]
    fn default_level_survives_a_round_trip() {
        let range = baseus_range();
        assert_eq!(percent_from_byte(ANC_DEFAULT_LEVEL, range), 37);
        assert_eq!(byte_from_percent(37, range), ANC_DEFAULT_LEVEL);
    }

    #[test]
    fn level_minimum_round_trips() {
        let range = baseus_range();
        assert_eq!(percent_from_byte(ANC_MIN_LEVEL, range), 0);
        assert_eq!(byte_from_percent(0, range), ANC_MIN_LEVEL);
    }

    #[test]
    fn level_maximum_never_reaches_ff() {
        let range = baseus_range();
        assert_eq!(percent_from_byte(ANC_MAX_LEVEL, range), 100);
        assert_eq!(byte_from_percent(100, range), ANC_MAX_LEVEL);
        assert_ne!(ANC_MAX_LEVEL, 0xFF);
    }

    #[test]
    fn every_percentage_stays_below_ff() {
        let range = baseus_range();
        for percent in 0..=100u8 {
            assert_ne!(byte_from_percent(percent, range), 0xFF);
        }
        // Out-of-range input is clamped, not wrapped.
        assert_eq!(byte_from_percent(200, range), ANC_MAX_LEVEL);
    }

    #[test]
    fn low_battery_warns_once_below_the_threshold() {
        assert_eq!(low_battery_action(15, false), LowBattery::Notify);
        assert_eq!(low_battery_action(15, true), LowBattery::Nothing);
    }

    #[test]
    fn low_battery_rearms_only_above_twenty() {
        assert_eq!(low_battery_action(21, true), LowBattery::Rearm);
        assert_eq!(low_battery_action(20, true), LowBattery::Nothing);
        assert_eq!(low_battery_action(16, false), LowBattery::Nothing);
    }

    #[test]
    fn low_battery_ignores_zero() {
        assert_eq!(low_battery_action(0, false), LowBattery::Nothing);
        assert_eq!(low_battery_action(0, true), LowBattery::Nothing);
    }

    #[test]
    fn gauges_only_fill_for_a_real_percentage() {
        assert_eq!(lit_for(Some(BatteryReading::Percent(84))), 8.4);
        assert_eq!(lit_for(Some(BatteryReading::InCase)), 0.0);
        assert_eq!(lit_for(Some(BatteryReading::Unknown(0xE4))), 0.0);
        assert_eq!(lit_for(None), 0.0);
    }

    #[test]
    fn optimistic_eq_wins_for_one_second() {
        let now = Instant::now();
        let selected = 1u8;
        let guard = Some((selected, now + Duration::from_secs(1)));
        assert!(eq_event_allowed(
            selected,
            guard,
            now + Duration::from_millis(500)
        ));
        assert!(!eq_event_allowed(
            2,
            guard,
            now + Duration::from_millis(999)
        ));
        assert!(eq_event_allowed(2, guard, now + Duration::from_secs(1)));
        assert!(eq_event_allowed(2, None, now));
    }

    #[test]
    fn anc_modes_only_include_supported_painted_modes() {
        let mut capabilities = Capabilities::default();
        assert!(ui_anc_modes(&capabilities).is_empty());
        capabilities.anc_modes = Some(vec![
            AncMode::Transparency,
            AncMode::Adaptive,
            AncMode::NoiseCancelling,
        ]);
        assert_eq!(
            ui_anc_modes(&capabilities),
            vec![AncMode::NoiseCancelling, AncMode::Transparency]
        );
        assert_eq!(
            supported_anc(&capabilities, AncMode::Off),
            AncMode::Transparency
        );
        assert_eq!(anc_pill_index(&capabilities, AncMode::Transparency), 1.0);
    }

    #[test]
    fn wakes_are_skipped_while_hidden_or_minimized() {
        assert!(should_schedule_wake(false, false));
        assert!(!should_schedule_wake(true, false));
        assert!(!should_schedule_wake(false, true));
        assert!(!should_schedule_wake(true, true));
    }
}
