//! Mandara Login — an animated, hyper-modern greetd greeter.
//!
//! * [`run`] opens the login screen: a full-screen GPUI window (inside a
//!   kiosk compositor such as `cage`) or, for `--demo`, an overlay layer
//!   surface on the running session.
//! * Backgrounds are AV1 clips decoded in pure Rust ([`media`]), a Ken
//!   Burns slideshow, or a generated aurora ([`background`]).
//! * [`greetd`] speaks greetd's IPC and drives multi-step PAM logins.
//! * [`install`] registers it as the system's display manager;
//!   [`install_probe`] reports its state to `mandara install`.
//!
//! The demo never contacts greetd, never checks the password against the
//! system, never starts a session and never calls power actions.

pub mod assets;
pub mod auth;
pub mod background;
pub mod cli;
pub mod config;
pub mod console;
pub mod console_unit;
pub mod greetd;
pub mod handoff;
pub mod i18n;
pub mod install;
pub mod install_probe;
pub mod keyring_pam;
pub mod manager;
pub mod media;
pub mod pacing;
pub mod power;
pub mod power_rule;
pub mod refresh;
pub mod same_copy;
pub mod session_log;
pub mod sessions;
pub mod users;
pub mod view;

use anyhow::{Context as _, Result, bail};
use gpui::layer_shell::KeyboardInteractivity;
use gpui::{
    App, AppContext as _, Bounds, WindowBackgroundAppearance, WindowBounds, WindowKind,
    WindowOptions, point, px, size,
};
use mandara_core::{LayerSurfaceSpec, SurfaceRole};

use std::sync::{Arc, Mutex};

use crate::config::GreeterConfig;

#[derive(Clone)]
struct AuthFanout {
    inner: Arc<Mutex<AuthFanoutInner>>,
}

struct AuthFanoutInner {
    txs: Vec<async_channel::Sender<(u64, crate::auth::AuthEvent)>>,
    last: Option<(u64, crate::auth::AuthEvent)>,
}

impl AuthFanout {
    fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(AuthFanoutInner {
                txs: Vec::new(),
                last: None,
            })),
        }
    }
    fn subscribe(&self) -> async_channel::Receiver<(u64, crate::auth::AuthEvent)> {
        let (tx, rx) = async_channel::unbounded();
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(ev) = inner.last.clone() {
            let _ = tx.try_send(ev);
        }
        inner.txs.push(tx);
        rx
    }
    fn push(&self, ev: (u64, crate::auth::AuthEvent)) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.last = Some(ev.clone());
        inner.txs.retain(|tx| !tx.is_closed());
        for tx in inner.txs.iter() {
            let _ = tx.try_send(ev.clone());
        }
    }
}

/// Wayland `app_id` of the greeter window.
pub const GREETER_APP_ID: &str = "org.mandara.greeter";

fn output_uuid(name: &str) -> uuid::Uuid {
    uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_DNS, name.as_bytes())
}

fn display_id_for_output(cx: &gpui::App, output_name: &str) -> Option<gpui::DisplayId> {
    let expected = output_uuid(output_name);
    cx.displays().into_iter().find_map(|d| match d.uuid() {
        Ok(u) if u == expected => Some(d.id()),
        _ => None,
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SurfacePlan {
    name: String,
    width: i32,
    height: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ReconcilePlan {
    remove: Vec<String>,
    create: Vec<SurfacePlan>,
}

fn configured_primary_output() -> Option<String> {
    let text = std::fs::read_to_string(mandara_config::paths::config_file()).ok()?;
    let cfg: mandara_config::ShellConfig = toml::from_str(&text).ok()?;
    let p = cfg.displays.primary.clone()?;
    let p = p.trim().to_string();
    (!p.is_empty()).then_some(p)
}

fn reconcile_plan(
    existing: &std::collections::HashMap<String, (i32, i32)>,
    desired: &[mandara_core::OutputGeometry],
) -> ReconcilePlan {
    let desired_names: std::collections::HashSet<&str> =
        desired.iter().map(|o| o.name.as_str()).collect();
    let mut remove: Vec<String> = existing
        .iter()
        .filter(|(name, (ew, eh))| {
            if !desired_names.contains(name.as_str()) {
                return true;
            }
            desired
                .iter()
                .find(|o| o.name.as_str() == name.as_str())
                .is_some_and(|o| o.width.max(320) != *ew || o.height.max(240) != *eh)
        })
        .map(|(name, _)| name.clone())
        .collect();
    remove.sort();
    let mut create = Vec::new();
    for out in desired {
        let w = out.width.max(320);
        let h = out.height.max(240);
        match existing.get(&out.name) {
            Some((ew, eh)) if *ew == w && *eh == h => {}
            _ => create.push(SurfacePlan {
                name: out.name.clone(),
                width: w,
                height: h,
            }),
        }
    }
    ReconcilePlan { remove, create }
}

/// Pick the outputs the greeter is shown on, per the display config.
/// `selected` mode falls back to all available outputs when none match, so
/// the login screen is never empty.
pub fn select_outputs(
    cfg: &crate::config::DisplayConfig,
    available: Vec<mandara_core::OutputGeometry>,
) -> Vec<mandara_core::OutputGeometry> {
    use tracing::warn;
    match cfg.mode {
        crate::config::DisplayMode::All => available,
        crate::config::DisplayMode::Selected => {
            let wanted: std::collections::HashSet<&str> =
                cfg.outputs.iter().map(String::as_str).collect();
            let picked: Vec<_> = available
                .iter()
                .filter(|o| wanted.contains(o.name.as_str()))
                .cloned()
                .collect();
            if picked.is_empty() {
                if !cfg.outputs.is_empty() {
                    warn!(
                        "none of the configured greeter outputs {:?} matched; falling back to all available outputs",
                        cfg.outputs
                    );
                }
                available
            } else {
                picked
            }
        }
    }
}



#[derive(Clone, Debug, Default)]
pub struct GreeterOptions {
    /// Overlay on the current session; nothing is authenticated or started.
    pub demo: bool,
    /// Force an overlay layer surface (default: demo only) instead of a
    /// full-screen toplevel window.
    pub layer_shell: Option<bool>,
    /// Override the configured language (`ar`, `en`, …).
    pub language: Option<String>,
    /// Override the configured theme id.
    pub theme: Option<String>,
    /// Override the backdrop (`auto`, `video`, `stills`, `aurora`).
    pub background: Option<String>,
    /// Override the display mode (`all`, `selected`).
    pub display_mode: Option<String>,
    /// Override the selected output identifiers (comma-separated).
    pub display_outputs: Option<String>,
    /// Apply a ready-made look first (`mandara`, `midnight-card`,
    /// `material-you`, `ghostline`, `chrome-halo`, `meridian`); the other
    /// overrides go on top.
    pub look: Option<String>,
    /// Override the colour scheme (`light`, `dark`).
    pub scheme: Option<String>,
    /// Demo only: play a scripted wrong-then-right login (for screenshots).
    pub autoplay: bool,
}

/// Opens the login screen and runs until a session starts (real mode) or
/// the demo is closed.
pub fn run(opts: GreeterOptions) -> Result<()> {
    if std::env::var_os("WAYLAND_DISPLAY").is_none() {
        bail!(
            "the greeter needs a Wayland compositor (WAYLAND_DISPLAY is not set); greetd should start it inside one, e.g. `cage -s -m last -- mandara greeter`"
        );
    }
    if !opts.demo && std::env::var_os("GREETD_SOCK").is_none() {
        bail!(
            "GREETD_SOCK is not set: `mandara greeter` must be started by greetd. Try `mandara greeter --demo` to preview it on this session."
        );
    }
    let mut config = GreeterConfig::load(opts.demo);
    if let Some(look) = &opts.look
        && !config.apply_look(look)
    {
        let ids: Vec<&str> = config::LOOKS.iter().map(|(id, _, _)| *id).collect();
        bail!("unknown look {look:?} ({})", ids.join(", "));
    }
    if let Some(lang) = &opts.language {
        config.language = lang.clone();
    }
    if let Some(theme) = &opts.theme {
        config.theme.preset = theme.clone();
    }
    if let Some(scheme) = &opts.scheme {
        config.theme.light = match scheme.to_ascii_lowercase().as_str() {
            "light" => true,
            "dark" => false,
            _ => bail!("unknown scheme {scheme:?} (light, dark)"),
        };
    }
    if let Some(bg) = &opts.background {
        config.background.mode = config::BackgroundMode::parse(bg).with_context(|| {
            format!("unknown background {bg:?} (auto, video, stills, aurora, solid)")
        })?;
    }
    if let Some(mode) = &opts.display_mode {
        config.display.mode = config::DisplayMode::parse(mode)
            .with_context(|| format!("unknown display mode {mode:?} (all, selected)"))?;
    }
    if let Some(outputs) = &opts.display_outputs {
        config.display.outputs = outputs
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .collect();
    }
    let autoplay = opts.autoplay && opts.demo;
    mandara_i18n::set_language(config.lang());
    let layer = opts.layer_shell.unwrap_or(opts.demo);
    let demo = opts.demo;
    tracing::info!(
        "mandara greeter: {} ({} mode, theme {}, language {})",
        if demo { "demo" } else { "greetd" },
        if layer { "overlay" } else { "fullscreen" },
        config.theme.preset,
        config.lang().code()
    );

    gpui_platform::application().with_assets(assets::GreeterAssets).run(move |cx: &mut App| {
        cx.set_global(mandara_ui::Fonts::resolve(&mandara_config::TypographyConfig::default(), cx));

        let config = config.clone();
        let (worker, src_rx) = match if demo { crate::auth::AuthWorker::spawn(true) } else { crate::auth::AuthWorker::spawn(false) } {
            Ok(v) => (Some(v.0), Some(v.1)),
            Err(e) => {
                tracing::error!("greeter auth: {e:#}");
                (None, None)
            }
        };
        let fanout = AuthFanout::new();
        if let Some(src_rx) = src_rx {
            let fanout2 = fanout.clone();
            std::thread::Builder::new().name("mandara-greeter-auth-fanout".into()).spawn(move || {
                while let Ok(ev) = src_rx.recv_blocking() {
                    fanout2.push(ev);
                }
            }).ok();
        }

        if !layer {
            let bounds = Bounds { origin: point(px(0.0), px(0.0)), size: size(px(1920.0), px(1080.0)) };
            let options = WindowOptions {
                titlebar: None,
                window_bounds: Some(WindowBounds::Fullscreen(bounds)),
                focus: true,
                show: true,
                kind: WindowKind::Normal,
                is_movable: false,
                is_resizable: true,
                is_minimizable: false,
                window_background: WindowBackgroundAppearance::Opaque,
                app_id: Some(GREETER_APP_ID.to_string()),
                inactive_frame_interval: None,
                ..Default::default()
            };
            let sa = worker.clone().map(|w| (w, fanout.subscribe()));
            let busy = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            if let Err(e) = cx.open_window(options, move |window, cx| cx.new(|cx| view::GreeterView::new_live_shared(demo, autoplay, config, window, cx, sa, busy))) {
                tracing::error!("greeter window: {e:#}");
                cx.quit();
            }
            return;
        }

        struct Surface {
            handle: gpui::WindowHandle<view::GreeterView>,
            width: i32,
            height: i32,
        }
        struct Manager {
            config: GreeterConfig,
            demo: bool,
            autoplay: bool,
            worker: Option<crate::auth::AuthWorker>,
            fanout: AuthFanout,
            shared_auth_busy: std::sync::Arc<std::sync::atomic::AtomicBool>,
            surfaces: std::collections::HashMap<String, Surface>,
        }
        impl Manager {
            fn open_surface(&mut self, out: SurfacePlan, display: Option<gpui::DisplayId>, primary: bool, cx: &mut App) -> bool {
                let keyboard = if self.autoplay {
                    KeyboardInteractivity::None
                } else if primary {
                    KeyboardInteractivity::Exclusive
                } else {
                    KeyboardInteractivity::OnDemand
                };
                let mut spec = LayerSurfaceSpec::overlay(SurfaceRole::Lock, size(px(out.width as f32), px(out.height as f32)), display).with_keyboard(keyboard);
                spec.role = SurfaceRole::Lock;
                let mut o = spec.window_options();
                o.focus = primary && !self.autoplay;
                o.window_background = WindowBackgroundAppearance::Opaque;
                let cfg = self.config.clone();
                let sa = self.worker.clone().map(|wk| (wk, self.fanout.subscribe()));
                let busy = self.shared_auth_busy.clone();
                let demo = self.demo;
                let autoplay = self.autoplay;
                let name = out.name.clone();
                match cx.open_window(o, move |window, cx| cx.new(|cx| view::GreeterView::new_live_shared(demo, autoplay, cfg, window, cx, sa, busy))) {
                    Ok(handle) => {
                        tracing::info!("greeter: created surface for output {} ({}x{})", name, out.width, out.height);
                        if primary {
                            // Best-effort: keep compositor focus/pointer on the primary greeter output.
                            let n = name.clone();
                            std::thread::spawn(move || {
                                let _ = std::process::Command::new("niri")
                                    .args(["msg", "action", "focus-monitor", &n])
                                    .status();
                            });
                        }
                        self.surfaces.insert(name, Surface { handle, width: out.width, height: out.height });
                        true
                    }
                    Err(e) => {
                        tracing::error!("greeter window for {}: {e:#}", name);
                        false
                    }
                }
            }

            fn reconcile(&mut self, cx: &mut App) {
                let available = mandara_core::query_outputs().unwrap_or_default();
                let desired = select_outputs(&self.config.display, available.clone());
                // Avoid churn when no outputs are reported but we already have a fallback surface.
                if desired.is_empty() && available.is_empty() && self.surfaces.len() == 1 && self.surfaces.contains_key("fallback") {
                    return;
                }
                let existing: std::collections::HashMap<String, (i32, i32)> = self.surfaces.iter().map(|(n, s)| (n.clone(), (s.width, s.height))).collect();
                let plan = reconcile_plan(&existing, &desired);

                for name in plan.remove {
                    if let Some(s) = self.surfaces.remove(&name) {
                        tracing::info!("greeter: removing surface for output {}", name);
                        let _ = s.handle.update(cx, |_, window, _| window.remove_window());
                    }
                }
                let has_primary = self.surfaces.keys().next().is_some();
                let primary_name = configured_primary_output()
                    .filter(|p| desired.iter().any(|o| &o.name == p))
                    .or_else(|| desired.first().map(|o| o.name.clone()));
                for (i, out) in plan.create.into_iter().enumerate() {
                    // Remove stale entry if any (size-changed recreate case).
                    if let Some(old) = self.surfaces.remove(&out.name) {
                        let _ = old.handle.update(cx, |_, window, _| window.remove_window());
                    }
                    let display = display_id_for_output(cx, &out.name);
                    if display.is_none() {
                        tracing::warn!("greeter: no matching GPUI display for output {:?}; compositor will choose placement", out.name);
                    }
                    let primary = (!has_primary && i == 0) || primary_name.as_deref() == Some(out.name.as_str());
                    self.open_surface(out, display, primary, cx);
                }

                // Safety: never leave without a usable surface if displays exist.
                if self.surfaces.is_empty() {
                    let fallback = available.into_iter().next().or_else(|| {
                        cx.displays().first().map(|d| {
                            let b = d.bounds();
                            mandara_core::OutputGeometry { name: "fallback".to_string(), x: 0, y: 0, width: f32::from(b.size.width) as i32, height: f32::from(b.size.height) as i32 }
                        })
                    });
                    if let Some(out) = fallback {
                        let plan = SurfacePlan { name: out.name, width: out.width.max(320), height: out.height.max(240) };
                        let _ = self.open_surface(plan, None, true, cx);
                    } else {
                        tracing::error!("greeter: no usable display found; cannot create login surface");
                    }
                }
            }
        }

        let manager = std::rc::Rc::new(std::cell::RefCell::new(Manager {
            config,
            demo,
            autoplay,
            worker,
            fanout: fanout.clone(),
            shared_auth_busy: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            surfaces: std::collections::HashMap::new(),
        }));
        manager.borrow_mut().reconcile(cx);

        let mgr = manager.clone();
        let _sub = cx.observe_displays(move |_event, cx| {
            mgr.borrow_mut().reconcile(cx);
        });
        std::mem::forget(_sub);
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{DisplayConfig, DisplayMode};
    fn out(name: &str, w: i32, h: i32) -> mandara_core::OutputGeometry {
        mandara_core::OutputGeometry {
            name: name.to_string(),
            x: 0,
            y: 0,
            width: w,
            height: h,
        }
    }

    #[test]
    fn select_outputs_all_returns_all() {
        let cfg = DisplayConfig {
            mode: DisplayMode::All,
            outputs: vec![],
        };
        let avail = vec![out("DP-1", 1920, 1080), out("HDMI-1", 2560, 1440)];
        let got = select_outputs(&cfg, avail.clone());
        assert_eq!(got.len(), 2);
    }

    #[test]
    fn select_outputs_selected_filters() {
        let cfg = DisplayConfig {
            mode: DisplayMode::Selected,
            outputs: vec!["HDMI-1".into()],
        };
        let avail = vec![out("DP-1", 1920, 1080), out("HDMI-1", 2560, 1440)];
        let got = select_outputs(&cfg, avail);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].name, "HDMI-1");
        assert_eq!(got[0].width, 2560);
    }

    #[test]
    fn select_outputs_selected_falls_back_when_none_match() {
        let cfg = DisplayConfig {
            mode: DisplayMode::Selected,
            outputs: vec!["MISSING".into()],
        };
        let avail = vec![out("DP-1", 1920, 1080)];
        let got = select_outputs(&cfg, avail.clone());
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].name, "DP-1");
    }

    #[test]
    fn select_outputs_selected_empty_list_falls_back() {
        let cfg = DisplayConfig {
            mode: DisplayMode::Selected,
            outputs: vec![],
        };
        let avail = vec![out("DP-1", 1920, 1080)];
        let got = select_outputs(&cfg, avail.clone());
        assert_eq!(got.len(), 1);
    }

    #[test]
    fn output_uuid_matches_gpui_formula() {
        // GPUI WaylandDisplay::uuid() uses Uuid::new_v5(&Uuid::NAMESPACE_DNS, name.as_bytes()).
        let name = "DP-1";
        let expected = uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_DNS, name.as_bytes());
        assert_eq!(super::output_uuid(name), expected);
    }

    #[test]
    fn output_uuid_differs_for_different_names() {
        assert_ne!(super::output_uuid("DP-1"), super::output_uuid("HDMI-A-1"));
    }

    #[test]
    fn output_uuid_is_stable() {
        assert_eq!(super::output_uuid("eDP-1"), super::output_uuid("eDP-1"));
    }

    fn plan(existing: &[(&str, i32, i32)], desired: &[(&str, i32, i32)]) -> super::ReconcilePlan {
        let existing = existing
            .iter()
            .map(|(n, w, h)| (n.to_string(), (*w, *h)))
            .collect();
        let desired: Vec<_> = desired.iter().map(|(n, w, h)| out(n, *w, *h)).collect();
        super::reconcile_plan(&existing, &desired)
    }

    #[test]
    fn reconcile_adds_new_output() {
        let p = plan(&[], &[("DP-1", 1920, 1080)]);
        assert!(p.remove.is_empty());
        assert_eq!(
            p.create,
            vec![super::SurfacePlan {
                name: "DP-1".into(),
                width: 1920,
                height: 1080
            }]
        );
    }

    #[test]
    fn reconcile_removes_disconnected_output() {
        let p = plan(&[("DP-1", 1920, 1080)], &[]);
        assert_eq!(p.remove, vec!["DP-1".to_string()]);
        assert!(p.create.is_empty());
    }

    #[test]
    fn reconcile_unchanged_output_is_noop() {
        let p = plan(&[("DP-1", 1920, 1080)], &[("DP-1", 1920, 1080)]);
        assert!(p.remove.is_empty());
        assert!(p.create.is_empty());
    }

    #[test]
    fn reconcile_changed_dimensions_recreate_only_affected() {
        let p = plan(
            &[("DP-1", 1920, 1080), ("HDMI-1", 2560, 1440)],
            &[("DP-1", 3840, 2160), ("HDMI-1", 2560, 1440)],
        );
        assert_eq!(p.remove, vec!["DP-1".to_string()]);
        assert_eq!(
            p.create,
            vec![super::SurfacePlan {
                name: "DP-1".into(),
                width: 3840,
                height: 2160
            }]
        );
    }

    #[test]
    fn reconcile_duplicate_events_are_idempotent() {
        let p1 = plan(&[], &[("DP-1", 1920, 1080)]);
        // after creation, existing contains it
        let p2 = plan(&[("DP-1", 1920, 1080)], &[("DP-1", 1920, 1080)]);
        assert_eq!(p1.create.len(), 1);
        assert!(p2.create.is_empty() && p2.remove.is_empty());
    }

    #[test]
    fn reconcile_selected_policy_reapplied_after_topology_change() {
        let cfg = DisplayConfig {
            mode: DisplayMode::Selected,
            outputs: vec!["HDMI-1".into()],
        };
        // initially only DP-1 available -> fallback to all (select_outputs behavior)
        let desired1 = select_outputs(&cfg, vec![out("DP-1", 1920, 1080)]);
        let p1 = plan(
            &[],
            &desired1
                .iter()
                .map(|o| (o.name.as_str(), o.width, o.height))
                .collect::<Vec<_>>(),
        );
        assert_eq!(p1.create[0].name, "DP-1");
        // HDMI-1 appears -> selection should pick HDMI-1 only
        let desired2 = select_outputs(
            &cfg,
            vec![out("DP-1", 1920, 1080), out("HDMI-1", 2560, 1440)],
        );
        let existing = std::collections::HashMap::from([("DP-1".to_string(), (1920, 1080))]);
        let desired2geom: Vec<_> = desired2;
        let p2 = super::reconcile_plan(&existing, &desired2geom);
        assert_eq!(p2.remove, vec!["DP-1".to_string()]);
        assert_eq!(
            p2.create,
            vec![super::SurfacePlan {
                name: "HDMI-1".into(),
                width: 2560,
                height: 1440
            }]
        );
    }

    #[test]
    fn reconcile_missing_selected_output_falls_back() {
        let cfg = DisplayConfig {
            mode: DisplayMode::Selected,
            outputs: vec!["HDMI-1".into()],
        };
        let desired = select_outputs(&cfg, vec![out("DP-1", 1920, 1080)]);
        // fallback returned DP-1
        let p = plan(
            &[],
            &desired
                .iter()
                .map(|o| (o.name.as_str(), o.width, o.height))
                .collect::<Vec<_>>(),
        );
        assert_eq!(p.create.len(), 1);
        assert_eq!(p.create[0].name, "DP-1");
    }

    #[test]
    fn reconcile_failed_create_can_retry_when_not_inserted() {
        // If open_surface failed, existing doesn't contain output; next plan will create again.
        let p = plan(&[], &[("DP-1", 1920, 1080)]);
        assert_eq!(p.create.len(), 1);
        let p2 = plan(&[], &[("DP-1", 1920, 1080)]);
        assert_eq!(p2.create.len(), 1);
    }
}
