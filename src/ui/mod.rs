pub mod sidebar;
pub mod theme;
pub mod view_cpu_windows;
pub mod view_dashboard;
pub mod view_games;
pub mod view_gpu;
pub mod view_safety;
pub mod view_storage_ram;
pub mod widgets;

use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender};
use eframe::egui::{self, Margin, ViewportCommand};

use crate::config::AppConfig;
use crate::games::AutoexecDiff;
use crate::profiles::ProfileId;
use crate::ui::sidebar::{draw_sidebar, NavTab};
use crate::ui::theme::{apply_theme, BG_CANVAS};
use crate::ui::view_cpu_windows::{draw_cpu_windows, AdminDraft};
use crate::ui::view_dashboard::draw_dashboard;
use crate::ui::view_games::{draw_games, CustomGameDraft};
use crate::ui::view_gpu::{draw_gpu, GpuDraftState};
use crate::ui::view_safety::draw_safety;
use crate::ui::view_storage_ram::{draw_storage_ram, StorageDraft};
use crate::ui::widgets::{draw_diff_modal, draw_toast_stack, ToastItem};
use crate::worker::{spawn_worker, SharedWorkerState, WorkerCmd, WorkerEvent};

#[cfg(target_os = "windows")]
use tray_icon::TrayIcon;

pub struct RawModeApp {
    config: AppConfig,
    active_tab: NavTab,
    selected_hero_mode: ProfileId,
    shared: Arc<RwLock<SharedWorkerState>>,
    cmd_tx: Sender<WorkerCmd>,
    evt_rx: Receiver<WorkerEvent>,

    // UI draft states (purely local, zero syscalls)
    gpu_draft: GpuDraftState,
    admin_draft: AdminDraft,
    storage_draft: StorageDraft,
    custom_game_draft: CustomGameDraft,
    diff_modal: Option<AutoexecDiff>,
    toasts: Vec<ToastItem>,

    // Tray & window lifecycle
    window_hidden: bool,
    allow_real_close: bool,
    #[cfg(target_os = "windows")]
    _tray: Option<TrayIcon>,
    tray_rx: Option<Receiver<TrayAction>>,
}

#[derive(Debug, Clone)]
pub enum TrayAction {
    ShowWindow,
    ActivateProfile(ProfileId),
    ResetGpuStock,
    Quit,
}

impl RawModeApp {
    pub fn new(cc: &eframe::CreationContext<'_>, start_minimized: bool) -> Self {
        apply_theme(&cc.egui_ctx);

        let config = AppConfig::load();
        let selected_hero_mode = config.active_profile.clone();

        let worker = spawn_worker(config.clone(), cc.egui_ctx.clone(), start_minimized);

        #[cfg(target_os = "windows")]
        let (tray, tray_rx) = setup_windows_tray(cc.egui_ctx.clone(), worker.cmd_tx.clone());
        #[cfg(not(target_os = "windows"))]
        let tray_rx: Option<Receiver<TrayAction>> = None;

        if start_minimized {
            cc.egui_ctx.send_viewport_cmd(ViewportCommand::Visible(false));
        }

        Self {
            config,
            active_tab: NavTab::Dashboard,
            selected_hero_mode,
            shared: worker.shared,
            cmd_tx: worker.cmd_tx,
            evt_rx: worker.evt_rx,
            gpu_draft: GpuDraftState::default(),
            admin_draft: AdminDraft::default(),
            storage_draft: StorageDraft::default(),
            custom_game_draft: CustomGameDraft::default(),
            diff_modal: None,
            toasts: Vec::new(),
            window_hidden: start_minimized,
            allow_real_close: false,
            #[cfg(target_os = "windows")]
            _tray: tray,
            tray_rx,
        }
    }

    fn drain_events(&mut self, ctx: &egui::Context) {
        while let Ok(evt) = self.evt_rx.try_recv() {
            match evt {
                WorkerEvent::Toast {
                    kind,
                    message,
                    undo_snapshot_id,
                } => {
                    self.toasts.push(ToastItem {
                        kind,
                        message,
                        undo_snapshot_id,
                        created_at: Instant::now(),
                    });
                    if self.toasts.len() > 5 {
                        self.toasts.remove(0);
                    }
                }
                WorkerEvent::ShowAutoexecDiff(diff) => {
                    self.diff_modal = Some(diff);
                }
                WorkerEvent::GpuCurrentSynced(vals) => {
                    if !self.gpu_draft.dirty {
                        self.gpu_draft.values = vals;
                        self.gpu_draft.initialized = true;
                    }
                }
                WorkerEvent::ConfigSynced(new_cfg) => {
                    self.config = new_cfg;
                }
                WorkerEvent::ShowWindow => {
                    self.window_hidden = false;
                    ctx.send_viewport_cmd(ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(ViewportCommand::Focus);
                    let _ = self.cmd_tx.try_send(WorkerCmd::SetUiVisible(true));
                }
                WorkerEvent::BusyFlag { .. } => {}
            }
        }

        if let Some(ref rx) = self.tray_rx {
            while let Ok(act) = rx.try_recv() {
                match act {
                    TrayAction::ShowWindow => {
                        self.window_hidden = false;
                        ctx.send_viewport_cmd(ViewportCommand::Visible(true));
                        ctx.send_viewport_cmd(ViewportCommand::Focus);
                        let _ = self.cmd_tx.try_send(WorkerCmd::SetUiVisible(true));
                    }
                    TrayAction::ActivateProfile(p) => {
                        self.selected_hero_mode = p.clone();
                        let _ = self.cmd_tx.try_send(WorkerCmd::ActivateProfile {
                            profile: p,
                            launch_game: false,
                        });
                    }
                    TrayAction::ResetGpuStock => {
                        let _ = self.cmd_tx.try_send(WorkerCmd::ResetGpuFactory);
                    }
                    TrayAction::Quit => {
                        self.allow_real_close = true;
                        let _ = self.cmd_tx.try_send(WorkerCmd::Shutdown);
                        ctx.send_viewport_cmd(ViewportCommand::Close);
                    }
                }
            }
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::Num1)) {
            self.active_tab = NavTab::Dashboard;
        } else if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::Num2)) {
            self.active_tab = NavTab::Games;
        } else if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::Num3)) {
            self.active_tab = NavTab::Gpu;
        } else if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::Num4)) {
            self.active_tab = NavTab::CpuWindows;
        } else if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::Num5)) {
            self.active_tab = NavTab::StorageRam;
        } else if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::Num6)) {
            self.active_tab = NavTab::Safety;
        }
    }
}

impl eframe::App for RawModeApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.drain_events(ctx);

        // Handle close button -> minimize to System Tray if enabled
        if ctx.input(|i| i.viewport().close_requested()) && !self.allow_real_close {
            if self.config.minimize_to_tray && self.tray_rx.is_some() {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                ctx.send_viewport_cmd(ViewportCommand::Visible(false));
                self.window_hidden = true;
                let _ = self.cmd_tx.try_send(WorkerCmd::SetUiVisible(false));
                return;
            }
        }

        // Zero-CPU idle when hidden in System Tray
        if self.window_hidden {
            return;
        }

        self.handle_shortcuts(ctx);

        // Read snapshot non-blockingly (clone quickly so RwLock read guard drops immediately)
        let shared = match self.shared.try_read() {
            Ok(g) => g.clone(),
            Err(_) => {
                ctx.request_repaint_after(Duration::from_millis(16));
                return;
            }
        };

        draw_sidebar(
            ctx,
            &mut self.active_tab,
            &self.config.active_profile,
            self.config.auto_detect_games,
            &shared,
        );

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(BG_CANVAS).inner_margin(Margin::same(16)))
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        match self.active_tab {
                            NavTab::Dashboard => draw_dashboard(
                                ui,
                                &mut self.config,
                                &mut self.selected_hero_mode,
                                &shared,
                                &self.cmd_tx,
                            ),
                            NavTab::Games => draw_games(
                                ui,
                                &mut self.config,
                                &shared,
                                &mut self.custom_game_draft,
                                &self.cmd_tx,
                            ),
                            NavTab::Gpu => draw_gpu(
                                ui,
                                &mut self.config,
                                &shared,
                                &mut self.gpu_draft,
                                &self.cmd_tx,
                            ),
                            NavTab::CpuWindows => draw_cpu_windows(
                                ui,
                                &shared,
                                &mut self.admin_draft,
                                &self.cmd_tx,
                            ),
                            NavTab::StorageRam => draw_storage_ram(
                                ui,
                                &shared,
                                &mut self.storage_draft,
                                &self.cmd_tx,
                            ),
                            NavTab::Safety => {
                                draw_safety(ui, &mut self.config, &shared, &self.cmd_tx)
                            }
                        }
                    });
            });

        draw_diff_modal(ctx, &mut self.diff_modal, &self.cmd_tx);
        draw_toast_stack(ctx, &mut self.toasts, &self.cmd_tx);

        // Smooth animation repaint only while toasts exist or GPU fan dot pulses
        if !self.toasts.is_empty() || self.active_tab == NavTab::Gpu {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        let _ = self.cmd_tx.try_send(WorkerCmd::Shutdown);
    }
}

#[cfg(target_os = "windows")]
fn setup_windows_tray(
    egui_ctx: egui::Context,
    _cmd_tx: Sender<WorkerCmd>,
) -> (Option<TrayIcon>, Option<Receiver<TrayAction>>) {
    use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

    let menu = Menu::new();
    let item_dota = MenuItem::new("Dota 2 Mode", true, None);
    let item_cs2 = MenuItem::new("CS2 Mode", true, None);
    let item_quiet = MenuItem::new("Daily Quiet", true, None);
    let item_stock = MenuItem::new("Reset GPU to Stock", true, None);
    let item_open = MenuItem::new("Open RawMode", true, None);
    let item_quit = MenuItem::new("Quit", true, None);

    let _ = menu.append(&item_dota);
    let _ = menu.append(&item_cs2);
    let _ = menu.append(&item_quiet);
    let _ = menu.append(&PredefinedMenuItem::separator());
    let _ = menu.append(&item_stock);
    let _ = menu.append(&PredefinedMenuItem::separator());
    let _ = menu.append(&item_open);
    let _ = menu.append(&item_quit);

    let (rgba, w, h) = crate::ui::theme::generate_app_icon_rgba();
    let Ok(icon) = Icon::from_rgba(rgba, w, h) else {
        return (None, None);
    };

    let tray = match TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip("RawMode v2.0 — Precision Hardware Deck")
        .with_icon(icon)
        .build()
    {
        Ok(t) => t,
        Err(_) => return (None, None),
    };

    let (tx, rx) = crossbeam_channel::bounded::<TrayAction>(16);

    let id_dota = item_dota.id().clone();
    let id_cs2 = item_cs2.id().clone();
    let id_quiet = item_quiet.id().clone();
    let id_stock = item_stock.id().clone();
    let id_open = item_open.id().clone();
    let id_quit = item_quit.id().clone();

    let ctx_m = egui_ctx.clone();
    let tx_m = tx.clone();
    let _ = std::thread::Builder::new()
        .name("rawmode-tray-menu".into())
        .spawn(move || {
            let menu_rx = MenuEvent::receiver();
            while let Ok(ev) = menu_rx.recv() {
                let act = if ev.id == id_dota {
                    Some(TrayAction::ActivateProfile(ProfileId::Dota2))
                } else if ev.id == id_cs2 {
                    Some(TrayAction::ActivateProfile(ProfileId::Cs2))
                } else if ev.id == id_quiet {
                    Some(TrayAction::ActivateProfile(ProfileId::QuietChill))
                } else if ev.id == id_stock {
                    Some(TrayAction::ResetGpuStock)
                } else if ev.id == id_open {
                    Some(TrayAction::ShowWindow)
                } else if ev.id == id_quit {
                    Some(TrayAction::Quit)
                } else {
                    None
                };
                if let Some(a) = act {
                    let _ = tx_m.try_send(a);
                    ctx_m.request_repaint();
                }
            }
        });

    let _ = std::thread::Builder::new()
        .name("rawmode-tray-icon".into())
        .spawn(move || {
            let icon_rx = TrayIconEvent::receiver();
            while let Ok(ev) = icon_rx.recv() {
                if let TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } = ev
                {
                    let _ = tx.try_send(TrayAction::ShowWindow);
                    egui_ctx.request_repaint();
                }
            }
        });

    (Some(tray), Some(rx))
}
