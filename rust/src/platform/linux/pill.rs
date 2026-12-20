//! Wayland layer-shell host for the desktop pill HUD.
//!
//! Handles Wayland connection, `LayerSurface` lifecycle, `wl_pointer` / `wl_keyboard`
//! events, SHM buffer allocation (`SlotPool`), Hyprland compositor rules/shortcuts,
//! and launching the main app window on Linux. Panel state and pixel drawing stay in
//! [`crate::desktop_pill`].

use std::time::{Duration, Instant};

use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_compositor, delegate_keyboard, delegate_layer, delegate_output, delegate_pointer,
    delegate_registry, delegate_seat, delegate_shm,
    output::{OutputHandler, OutputState},
    reexports::client::{
        globals::registry_queue_init,
        protocol::{wl_keyboard, wl_output, wl_pointer, wl_seat, wl_shm, wl_surface},
        Connection, QueueHandle,
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers, RepeatInfo},
        pointer::{PointerEvent, PointerEventKind, PointerHandler, BTN_LEFT},
        Capability, SeatHandler, SeatState,
    },
    shell::{
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
            LayerSurfaceConfigure,
        },
        WaylandSurface,
    },
    shm::{slot::SlotPool, Shm, ShmHandler},
};

use crate::platform::{PillFrontend, PillHost, PillKey};

pub struct LinuxPillHost;

pub static LINUX_PILL_HOST: LinuxPillHost = LinuxPillHost;

const BIND_DESCRIPTION: &str = "Chronos: mostrar/esconder pílula";

impl PillHost for LinuxPillHost {
    fn is_supported(&self) -> bool {
        super::wayland_available()
    }

    fn spawn(&self, make_frontend: fn() -> Result<Box<dyn PillFrontend>, String>) -> Result<(), String> {
        std::thread::Builder::new()
            .name("chronos-desktop-pill".into())
            .spawn(move || loop {
                if super::wayland_available() {
                    match std::panic::catch_unwind(|| run_session_with(make_frontend, None, false)) {
                        Ok(Err(e)) if e.contains("layer-shell") => {
                            eprintln!("chronos desktop pill: {e}; disabled");
                            return;
                        }
                        Ok(Err(e)) => eprintln!("chronos desktop pill: {e}; retrying"),
                        Ok(Ok(())) => {}
                        Err(_) => eprintln!("chronos desktop pill: crashed; retrying"),
                    }
                    std::thread::sleep(Duration::from_secs(10));
                } else {
                    std::thread::sleep(Duration::from_secs(2));
                }
            })
            .map(|_| ())
            .map_err(|e| format!("failed spawning pill thread: {e}"))
    }
}

/// Registers Alt+Shift+C in Hyprland (release daemon only) to run
/// `chronos_proxy --toggle-pill`. Never replaces a binding the user already has on that
/// combination; runtime binds vanish on config reload, so this is re-checked every minute.
fn ensure_shortcut() {
    if crate::profile::is_dev() || super::resolve_hyprland_instance().is_none() {
        return;
    }
    let Ok(out) = super::hyprctl_command().args(["binds", "-j"]).output() else {
        return;
    };
    let binds: Vec<serde_json::Value> = serde_json::from_slice(&out.stdout).unwrap_or_default();
    // modmask: SHIFT = 1, ALT = 8.
    let taken = binds.iter().any(|b| {
        b.get("key")
            .and_then(|k| k.as_str())
            .is_some_and(|k| k.eq_ignore_ascii_case("c"))
            && b.get("modmask").and_then(|m| m.as_u64()) == Some(9)
            && b.get("submap")
                .and_then(|s| s.as_str())
                .unwrap_or("")
                .is_empty()
    });
    if taken {
        return;
    }
    let Some(exe) = std::env::current_exe().ok().map(|p| p.to_string_lossy().to_string()) else {
        return;
    };
    let cmd = format!("{exe} --toggle-pill");
    let lua = format!(
        r#"hl.bind("ALT + SHIFT + C", hl.dsp.exec_cmd({}), {{ description = {} }})"#,
        serde_json::to_string(&cmd).unwrap_or_default(),
        serde_json::to_string(BIND_DESCRIPTION).unwrap_or_default()
    );
    let ok = super::hyprctl_command()
        .args(["eval", &lua])
        .output()
        .is_ok_and(|o| {
            o.status.success() && !String::from_utf8_lossy(&o.stdout).to_lowercase().contains("error")
        });
    if !ok {
        // Older Hyprland (hyprland.conf syntax).
        let _ = super::hyprctl_command()
            .args(["keyword", "bind", &format!("ALT SHIFT, C, exec, {cmd}")])
            .output();
    }
}

/// Hyprland animates layer surfaces when they move, so dragging the pill lagged behind
/// the mouse (~200 ms). Turn the animation off for the pill only; re-applied every
/// minute because reloading the Hyprland config drops runtime rules.
fn apply_compositor_rules() {
    if super::resolve_hyprland_instance().is_none() {
        return;
    }
    let run = |args: &[&str]| {
        super::hyprctl_command()
            .args(args)
            .output()
            .map(|o| {
                let out = String::from_utf8_lossy(&o.stdout).to_lowercase();
                o.status.success()
                    && !out.contains("error")
                    && !out.contains("can't")
                    && !out.contains("invalid")
            })
            .unwrap_or(false)
    };
    let _ = run(&[
        "eval",
        r#"hl.layer_rule({ match = { namespace = "^chronos-pill$" }, no_anim = true, animation = "none" })"#,
    ]) || run(&["keyword", "layerrule", "no_anim on, match:namespace ^(chronos-pill)$"])
        || run(&["keyword", "layerrule", "noanim, ^(chronos-pill)$"]);
}

/// Brings up the Chronos window (launching the app activates the running instance).
fn open_app_window() {
    let path = crate::profile::data_dir().join("app.json");
    let exe = std::fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
        .and_then(|v| v.get("exe").and_then(|e| e.as_str()).map(str::to_string));
    let Some(exe) = exe.filter(|e| std::path::Path::new(e).is_file()) else {
        return;
    };
    let unit = format!(
        "chronos-show-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0)
    );
    let ok = std::process::Command::new("systemd-run")
        .args(["--user", "--collect", "--quiet", "--unit", &unit, &exe])
        .status()
        .is_ok_and(|s| s.success());
    if !ok {
        if let Ok(mut child) = std::process::Command::new(&exe).spawn() {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
    }
}

struct WaylandPillRunner {
    registry_state: RegistryState,
    output_state: OutputState,
    seat_state: SeatState,
    compositor: CompositorState,
    layer_shell: LayerShell,
    shm: Shm,
    pool: Option<SlotPool>,
    layer: Option<LayerSurface>,
    pointer: Option<wl_pointer::WlPointer>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    configured: bool,
    buffer_scale: u32,
    last_pos: Option<(i32, i32)>,
    keyboard_mode: Option<bool>,
    repeat_enabled: bool,
    repeat_delay: Duration,
    repeat_interval: Duration,
    frame_pending: Option<Instant>,
    frontend: Box<dyn PillFrontend>,
}

impl WaylandPillRunner {
    fn output_size(&self) -> (i32, i32) {
        self.output_state
            .outputs()
            .filter_map(|o| self.output_state.info(&o))
            .filter_map(|i| i.logical_size)
            .next()
            .unwrap_or((1920, 1080))
    }

    fn unmap(&mut self) {
        self.layer = None;
        self.configured = false;
        self.last_pos = None;
        self.keyboard_mode = None;
        self.frame_pending = None;
        self.frontend.on_closed();
    }

    fn update(&mut self, qh: &QueueHandle<Self>) {
        let output_size = self.output_size();
        let Some(plan) = self.frontend.plan_surface(output_size) else {
            self.unmap();
            return;
        };
        if self.layer.is_none() {
            let surface = self.compositor.create_surface(qh);
            let layer = self.layer_shell.create_layer_surface(
                qh,
                surface,
                Layer::Overlay,
                Some("chronos-pill"),
                None,
            );
            layer.set_anchor(Anchor::TOP | Anchor::LEFT);
            layer.set_keyboard_interactivity(KeyboardInteractivity::None);
            layer.set_exclusive_zone(-1);
            layer.set_margin(plan.y, 0, 0, plan.x);
            layer.set_size(plan.width, plan.height);
            layer.commit();
            self.layer = Some(layer);
            self.last_pos = Some((plan.x, plan.y));
            self.keyboard_mode = Some(false);
            self.configured = false;
            return;
        }
        if let Some(layer) = &self.layer {
            layer.set_size(plan.width, plan.height);
            if self.last_pos != Some((plan.x, plan.y)) {
                layer.set_margin(plan.y, 0, 0, plan.x);
                self.last_pos = Some((plan.x, plan.y));
            }
            if self.keyboard_mode != Some(plan.wants_keyboard) {
                layer.set_keyboard_interactivity(if plan.wants_keyboard {
                    KeyboardInteractivity::OnDemand
                } else {
                    KeyboardInteractivity::None
                });
                self.keyboard_mode = Some(plan.wants_keyboard);
            }
        }
        self.draw(plan.width, plan.height, qh);
    }

    fn flush_update(&mut self, qh: &QueueHandle<Self>) {
        if self.frontend.take_open_app_request() {
            open_app_window();
        }
        if self
            .frontend
            .take_pending_redraw(self.frame_pending, Instant::now())
        {
            self.update(qh);
        }
    }

    fn draw(&mut self, lw: u32, lh: u32, qh: &QueueHandle<Self>) {
        if !self.configured {
            return;
        }
        let bs = self.buffer_scale.max(1);
        if !self.frontend.needs_redraw_pixels(bs) {
            if let Some(layer) = &self.layer {
                layer.commit();
            }
            return;
        }
        let (w, h) = (lw * bs, lh * bs);
        let stride = w as i32 * 4;
        let needed = (w * h * 4) as usize;
        if self.pool.as_ref().is_none_or(|p| p.len() < needed * 2) {
            self.pool = SlotPool::new(needed * 2, &self.shm).ok();
        }
        let Some(pool) = self.pool.as_mut() else {
            return;
        };
        let Ok((buffer, buf)) =
            pool.create_buffer(w as i32, h as i32, stride, wl_shm::Format::Argb8888)
        else {
            return;
        };
        self.frontend.draw(buf, w, h, bs);
        let Some(layer) = &self.layer else {
            return;
        };
        let surface = layer.wl_surface();
        let _ = layer.set_buffer_scale(bs);
        surface.damage_buffer(0, 0, w as i32, h as i32);
        // Pace redraws to the display: the next one waits for this frame.
        surface.frame(qh, surface.clone());
        self.frame_pending = Some(Instant::now());
        if buffer.attach_to(surface).is_ok() {
            layer.commit();
        }
    }
}

impl CompositorHandler for WaylandPillRunner {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        f: i32,
    ) {
        let bs = f.max(1) as u32;
        self.buffer_scale = bs;
        self.frontend.on_scale_changed(bs);
    }
    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: wl_output::Transform,
    ) {
    }
    fn frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: u32,
    ) {
        self.frame_pending = None;
    }
    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for WaylandPillRunner {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {
        self.frontend.on_output_updated();
    }
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl LayerShellHandler for WaylandPillRunner {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &LayerSurface) {
        self.unmap();
    }
    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &LayerSurface,
        _: LayerSurfaceConfigure,
        _: u32,
    ) {
        self.configured = true;
        self.frontend.on_configure();
    }
}

impl SeatHandler for WaylandPillRunner {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
    fn new_capability(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seat_state.get_pointer(qh, &seat).ok();
        }
        if capability == Capability::Keyboard && self.keyboard.is_none() {
            self.keyboard = self.seat_state.get_keyboard(qh, &seat, None).ok();
        }
    }
    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Pointer {
            if let Some(p) = self.pointer.take() {
                p.release();
            }
        }
        if capability == Capability::Keyboard {
            if let Some(k) = self.keyboard.take() {
                k.release();
            }
        }
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl KeyboardHandler for WaylandPillRunner {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: &wl_surface::WlSurface,
        _: u32,
        _: &[u32],
        _: &[Keysym],
    ) {
    }
    fn leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: &wl_surface::WlSurface,
        _: u32,
    ) {
        self.frontend.on_keyboard_leave();
    }
    fn press_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        let key = match event.keysym {
            Keysym::BackSpace => PillKey::BackSpace,
            Keysym::Return | Keysym::KP_Enter => PillKey::Enter,
            Keysym::Escape => PillKey::Escape,
            Keysym::Down => PillKey::Down,
            Keysym::Up => PillKey::Up,
            _ => match event.utf8.as_deref() {
                Some(text) => {
                    let clean: String = text.chars().filter(|c| !c.is_control()).collect();
                    if clean.is_empty() {
                        PillKey::Other
                    } else {
                        PillKey::Text(clean)
                    }
                }
                None => PillKey::Other,
            },
        };
        self.frontend.on_key_press(
            key,
            event.raw_code,
            self.repeat_enabled,
            self.repeat_delay,
            self.repeat_interval,
        );
    }
    fn release_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        self.frontend.on_key_release(event.raw_code);
    }
    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        _: Modifiers,
        _: u32,
    ) {
    }
    fn update_repeat_info(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        info: RepeatInfo,
    ) {
        match info {
            RepeatInfo::Disable => {
                self.repeat_enabled = false;
            }
            RepeatInfo::Repeat { delay, rate } => {
                self.repeat_enabled = true;
                self.repeat_delay = Duration::from_millis(delay.max(50) as u64);
                self.repeat_interval =
                    Duration::from_millis((1000 / rate.get().max(1)) as u64).max(Duration::from_millis(10));
            }
        }
    }
}

impl PointerHandler for WaylandPillRunner {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        let Some(surface) = self.layer.as_ref().map(|l| l.wl_surface().clone()) else {
            return;
        };
        let output_size = self.output_size();
        for ev in events {
            if ev.surface != surface {
                continue;
            }
            let (lx, ly) = ev.position;
            match ev.kind {
                PointerEventKind::Press { button, .. } if button == BTN_LEFT => {
                    self.frontend.on_pointer_press(lx, ly);
                }
                PointerEventKind::Motion { .. } => {
                    if let Some((nx, ny)) = self.frontend.on_pointer_motion(lx, ly, output_size) {
                        if let Some(layer) = &self.layer {
                            layer.set_margin(ny, 0, 0, nx);
                            layer.commit();
                            self.last_pos = Some((nx, ny));
                        }
                    }
                }
                PointerEventKind::Release { button, .. } if button == BTN_LEFT => {
                    self.frontend.on_pointer_release();
                }
                PointerEventKind::Axis { vertical, .. } => {
                    self.frontend
                        .on_pointer_scroll(vertical.discrete, vertical.absolute);
                }
                PointerEventKind::Leave { .. } => {
                    self.frontend.on_pointer_leave();
                }
                _ => {}
            }
        }
    }
}

impl ShmHandler for WaylandPillRunner {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for WaylandPillRunner {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState, SeatState];
}

delegate_compositor!(WaylandPillRunner);
delegate_output!(WaylandPillRunner);
delegate_shm!(WaylandPillRunner);
delegate_seat!(WaylandPillRunner);
delegate_pointer!(WaylandPillRunner);
delegate_keyboard!(WaylandPillRunner);
delegate_layer!(WaylandPillRunner);
delegate_registry!(WaylandPillRunner);

/// One Wayland session: connects and drives `frontend` until the compositor goes away
/// (or `stop_after`). `is_preview` skips registering global Hyprland shortcuts.
pub(crate) fn run_session_with(
    make_frontend: impl FnOnce() -> Result<Box<dyn PillFrontend>, String>,
    stop_after: Option<Duration>,
    is_preview: bool,
) -> Result<(), String> {
    let started = Instant::now();
    let conn = super::connect_wayland()?;
    let (globals, mut queue) = registry_queue_init(&conn).map_err(|e| format!("registry: {e}"))?;
    let qh = queue.handle();
    let compositor = CompositorState::bind(&globals, &qh).map_err(|e| format!("compositor: {e}"))?;
    let layer_shell = LayerShell::bind(&globals, &qh).map_err(|_| "no layer-shell (GNOME?)".to_string())?;
    let shm = Shm::bind(&globals, &qh).map_err(|e| format!("shm: {e}"))?;
    let frontend = make_frontend()?;

    let mut runner = WaylandPillRunner {
        registry_state: RegistryState::new(&globals),
        output_state: OutputState::new(&globals, &qh),
        seat_state: SeatState::new(&globals, &qh),
        compositor,
        layer_shell,
        shm,
        pool: None,
        layer: None,
        pointer: None,
        keyboard: None,
        configured: false,
        buffer_scale: 1,
        last_pos: None,
        keyboard_mode: None,
        repeat_enabled: true,
        repeat_delay: Duration::from_millis(450),
        repeat_interval: Duration::from_millis(40),
        frame_pending: None,
        frontend,
    };

    // Outputs and seats are announced in the first roundtrips.
    queue.roundtrip(&mut runner).map_err(|e| format!("roundtrip: {e}"))?;
    queue.roundtrip(&mut runner).map_err(|e| format!("roundtrip: {e}"))?;

    let fd = {
        use std::os::fd::AsRawFd;
        conn.backend().poll_fd().as_raw_fd()
    };
    let mut last_rules = Instant::now() - Duration::from_secs(120);

    loop {
        if last_rules.elapsed() >= Duration::from_secs(60) {
            last_rules = Instant::now();
            apply_compositor_rules();
            if !is_preview {
                ensure_shortcut();
            }
        }
        queue.dispatch_pending(&mut runner).map_err(|e| format!("dispatch: {e}"))?;
        queue.flush().map_err(|e| format!("flush: {e}"))?;
        if let Some(guard) = queue.prepare_read() {
            let poll_ms = runner.frontend.poll_timeout_ms(Instant::now());
            let mut pfd = libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: one valid pollfd for the duration of the call.
            let ready = unsafe { libc::poll(&mut pfd, 1, poll_ms) };
            if ready > 0 {
                match guard.read() {
                    Ok(_) => {}
                    // poll() may report readiness spuriously: just try again.
                    Err(smithay_client_toolkit::reexports::client::backend::WaylandError::Io(e))
                        if e.kind() == std::io::ErrorKind::WouldBlock => {}
                    Err(e) => return Err(format!("read: {e}")),
                }
            }
        }
        queue.dispatch_pending(&mut runner).map_err(|e| format!("dispatch: {e}"))?;
        runner.frontend.tick(Instant::now());
        runner.flush_update(&qh);
        if stop_after.is_some_and(|d| started.elapsed() >= d) {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::Platform;

    struct EnvVarGuard {
        key: &'static str,
        prev: Option<std::ffi::OsString>,
    }

    impl EnvVarGuard {
        fn remove(key: &'static str) -> Self {
            let prev = std::env::var_os(key);
            std::env::remove_var(key);
            Self { key, prev }
        }
    }

    impl Drop for EnvVarGuard {
        fn drop(&mut self) {
            match &self.prev {
                Some(v) => std::env::set_var(self.key, v),
                None => std::env::remove_var(self.key),
            }
        }
    }

    #[test]
    #[ignore = "live Wayland+Hyprland test without WAYLAND_DISPLAY / HYPRLAND_INSTANCE_SIGNATURE"]
    fn live_pill_connects_and_reads_active_window_without_session_env_vars() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _g_wd = EnvVarGuard::remove("WAYLAND_DISPLAY");
        let _g_hs = EnvVarGuard::remove("HYPRLAND_INSTANCE_SIGNATURE");

        assert!(LINUX_PILL_HOST.is_supported());
        let win = super::super::LINUX_PLATFORM
            .active_window()
            .focused_window()
            .expect("focused_window");
        assert!(win.is_some(), "expected Hyprland active window without env vars");
        let conn = super::super::connect_wayland().expect("connect_wayland");
        let (globals, mut queue) = registry_queue_init(&conn).expect("registry");
        let qh = queue.handle();
        let _layer_shell = LayerShell::bind(&globals, &qh).expect("layer-shell");
        let _ = queue.roundtrip(&mut DummyRegistry(RegistryState::new(&globals)));
    }

    struct DummyRegistry(RegistryState);
    impl ProvidesRegistryState for DummyRegistry {
        fn registry(&mut self) -> &mut RegistryState {
            &mut self.0
        }
        registry_handlers![];
    }
    impl LayerShellHandler for DummyRegistry {
        fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &LayerSurface) {}
        fn configure(
            &mut self,
            _: &Connection,
            _: &QueueHandle<Self>,
            _: &LayerSurface,
            _: LayerSurfaceConfigure,
            _: u32,
        ) {
        }
    }
    delegate_layer!(DummyRegistry);
    delegate_registry!(DummyRegistry);
}
