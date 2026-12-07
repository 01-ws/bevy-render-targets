//! The launcher: `launcher.toml` next to it (in a macOS application bundle,
//! in `Contents/Resources`) names the game.
//!
//! - Shows the menu, or starts the game straight away when the player ticked
//!   "Don't ask again" and that GPU and API are still here, or when there is
//!   nothing to choose (one GPU with one API).
//! - Hold Shift while starting it, or pass `--choose`, to get the menu anyway.
//! - `--list` prints the GPUs and APIs found, and exits.
//! - Every other argument is passed on to the game.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;

use bevy_render_launcher::{
    Backend, Choice, Gpu, LauncherConfig, detect, launch, launch_in_place, only_option,
};
use eframe::egui;

fn main() -> ExitCode {
    let base = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(PathBuf::from))
        .unwrap_or_default();

    let mut choose = shift_held();
    let mut extra_args: Vec<OsString> = Vec::new();
    for arg in std::env::args_os().skip(1) {
        if arg == "--choose" {
            choose = true;
        } else {
            extra_args.push(arg);
        }
    }

    let (config, error) = match LauncherConfig::load(&LauncherConfig::path(&base)) {
        Ok(config) => (config, None),
        Err(error) => (LauncherConfig::default(), Some(error)),
    };
    let gpus = detect(&config.backends);
    if extra_args.first().is_some_and(|arg| arg == "--list") {
        // Redirect to see it from a release build: `launcher --list > gpus.txt`.
        for gpu in &gpus {
            println!(
                "{} [{:04x}:{:04x}, {}]",
                gpu.name,
                gpu.vendor,
                gpu.device,
                gpu.kind.label()
            );
            for api in &gpu.apis {
                println!(
                    "    {:<10} WGPU_ADAPTER_NAME={:?}  driver: {}",
                    api.backend.label(),
                    api.adapter_name,
                    api.driver
                );
            }
        }
        return ExitCode::SUCCESS;
    }
    let remembered = Choice::load(&config.title);

    if error.is_none()
        && !choose
        && let Some(choice) = remembered.as_ref().filter(|choice| choice.skip_menu)
        && let Some((_, api)) = choice.find(&gpus)
        && launch_in_place(&config, &base, Some(api), &extra_args).is_ok()
    {
        return ExitCode::SUCCESS;
    }

    // One GPU with one API: nothing to ask.
    if error.is_none()
        && !choose
        && let Some(api) = only_option(&gpus)
        && launch_in_place(&config, &base, api, &extra_args).is_ok()
    {
        return ExitCode::SUCCESS;
    }

    let mut menu = Menu::new(config, base, gpus, remembered, extra_args);
    menu.error = error;
    // The height is fitted to the contents after the first frame.
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(format!("Launch {}", menu.config.title))
            .with_inner_size([WIDTH, 300.0])
            .with_resizable(false)
            .with_maximize_button(false),
        renderer: eframe::Renderer::Glow,
        centered: true,
        ..Default::default()
    };
    let title = format!("Launch {}", menu.config.title);
    match eframe::run_native(&title, options, Box::new(|_| Ok(Box::new(menu)))) {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}

const WIDTH: f32 = 460.0;

struct Menu {
    /// The window height last asked for, to fit the contents.
    height: f32,
    config: LauncherConfig,
    base: PathBuf,
    gpus: Vec<Gpu>,
    extra_args: Vec<OsString>,
    gpu: usize,
    backend: Option<Backend>,
    skip_menu: bool,
    error: Option<String>,
}

impl Menu {
    fn new(
        config: LauncherConfig,
        base: PathBuf,
        gpus: Vec<Gpu>,
        remembered: Option<Choice>,
        extra_args: Vec<OsString>,
    ) -> Self {
        let found = remembered.as_ref().and_then(|choice| choice.find(&gpus));
        let gpu = found.map_or(0, |(index, _)| index);
        let backend = found
            .map(|(_, api)| api.backend)
            .or_else(|| gpus.get(gpu).and_then(|gpu| config.default_backend(gpu)));
        Self {
            height: 0.0,
            skip_menu: remembered.is_some_and(|choice| choice.skip_menu),
            config,
            base,
            gpus,
            extra_args,
            gpu,
            backend,
            error: None,
        }
    }

    /// Starts the game, in one of the config's `modes` or the plain way.
    fn play(&mut self, ctx: &egui::Context, mode: Option<usize>) {
        let gpu = self.gpus.get(self.gpu);
        let api = gpu
            .zip(self.backend)
            .and_then(|(gpu, backend)| gpu.api(backend));
        if let (Some(gpu), Some(api)) = (gpu, api)
            && let Err(error) =
                Choice::new(gpu, api.backend, self.skip_menu).save(&self.config.title)
        {
            // Not worth stopping the game for.
            eprintln!("launcher: could not remember the choice: {error}");
        }
        let mut args = self.extra_args.clone();
        if let Some(mode) = mode.and_then(|index| self.config.modes.get(index)) {
            args.extend(mode.args.iter().map(OsString::from));
        }
        match launch(&self.config, &self.base, api, &args) {
            Ok(_) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            Err(error) => self.error = Some(error),
        }
    }
}

impl eframe::App for Menu {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        // CentralPanel paints the whole window, not only what the contents use.
        let used = egui::CentralPanel::default().show(ui, |ui| {
            ui.heading(&self.config.title);
            ui.add_space(6.0);

            ui.label(egui::RichText::new("Graphics card").strong());
            if self.gpus.is_empty() {
                ui.label("No GPU found. Play lets the game pick.");
            }
            let before = self.gpu;
            for (index, gpu) in self.gpus.iter().enumerate() {
                let apis: Vec<&str> = gpu.apis.iter().map(|api| api.backend.label()).collect();
                ui.radio_value(
                    &mut self.gpu,
                    index,
                    format!("{}  ({}; {})", gpu.name, gpu.kind.label(), apis.join(", ")),
                );
            }
            if self.gpu != before {
                // Keep the API if the new GPU has it.
                let gpu = &self.gpus[self.gpu];
                if self
                    .backend
                    .is_none_or(|backend| gpu.api(backend).is_none())
                {
                    self.backend = self.config.default_backend(gpu);
                }
            }

            ui.add_space(8.0);
            ui.label(egui::RichText::new("Graphics API").strong());
            let gpu = self.gpus.get(self.gpu);
            for &backend in &self.config.backends {
                let api = gpu.and_then(|gpu| gpu.api(backend));
                let mut text = backend.label().to_string();
                if self.config.preferred_backend == Some(backend) {
                    text.push_str("  (recommended)");
                }
                let response = ui.add_enabled(
                    api.is_some(),
                    egui::RadioButton::new(self.backend == Some(backend), text),
                );
                if response.clicked() {
                    self.backend = Some(backend);
                }
                let detail = match api {
                    Some(api) if !api.driver.is_empty() => format!("Driver {}", api.driver),
                    Some(_) => String::new(),
                    None => "Not available on this graphics card".into(),
                };
                let note = self.config.notes.get(&backend).cloned().unwrap_or_default();
                let line = [note, detail]
                    .into_iter()
                    .filter(|part| !part.is_empty())
                    .collect::<Vec<_>>()
                    .join(" · ");
                if !line.is_empty() {
                    ui.indent(backend.env_value(), |ui| ui.weak(line));
                }
            }

            ui.add_space(8.0);
            ui.checkbox(&mut self.skip_menu, "Don't ask again")
                .on_hover_text("Hold Shift while starting the launcher to see this menu again.");
            if let Some(error) = &self.error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }

            ui.add_space(8.0);
            let buttons = ui.horizontal(|ui| {
                let play = ui.add_sized([90.0, 28.0], egui::Button::new("Play"));
                let mut mode = None;
                for (index, entry) in self.config.modes.iter().enumerate() {
                    let mut button = ui.add_sized([90.0, 28.0], egui::Button::new(&entry.label));
                    if !entry.hint.is_empty() {
                        button = button.on_hover_text(&entry.hint);
                    }
                    if button.clicked() {
                        mode = Some(index);
                    }
                }
                let cancel = ui.add_sized([90.0, 28.0], egui::Button::new("Cancel"));
                let (enter, escape) = ui.input(|input| {
                    (
                        input.key_pressed(egui::Key::Enter),
                        input.key_pressed(egui::Key::Escape),
                    )
                });
                if play.clicked() || enter {
                    self.play(&ctx, None);
                } else if mode.is_some() {
                    self.play(&ctx, mode);
                }
                if cancel.clicked() || escape {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
            // The last row's bottom: the panel itself fills the window, so
            // its own size would feed back into the height.
            buttons.response.rect.max.y
        });

        // Fit the window to the contents (the error line can come and go).
        let height = (used.inner + 12.0).ceil();
        if (height - self.height).abs() > 1.0 {
            self.height = height;
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(WIDTH, height)));
        }
    }
}

#[cfg(windows)]
fn shift_held() -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_SHIFT};
    // SAFETY: reads the keyboard state; no pointers involved.
    unsafe { GetAsyncKeyState(VK_SHIFT as i32) as u16 & 0x8000 != 0 }
}

#[cfg(target_os = "macos")]
fn shift_held() -> bool {
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventSourceFlagsState(state_id: i32) -> u64;
    }
    const COMBINED_SESSION_STATE: i32 = 0;
    const SHIFT: u64 = 0x0002_0000; // kCGEventFlagMaskShift
    // SAFETY: reads the modifier state; no pointers involved.
    unsafe { CGEventSourceFlagsState(COMBINED_SESSION_STATE) & SHIFT != 0 }
}

#[cfg(not(any(windows, target_os = "macos")))]
fn shift_held() -> bool {
    false
}
