#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod music;

use eframe::egui::{self, RichText, Ui};
use music::{Source, Tags};
use std::{
    path::PathBuf,
    sync::mpsc::{self, Receiver, TryRecvError},
};

#[derive(Default)]
struct App {
    url: String,
    source: Option<Source>,
    tags: Tags,
    cover: Option<PathBuf>,
    folder: Option<PathBuf>,
    status: String,
    job: Option<Receiver<Result<Outcome, String>>>,
}

enum Outcome {
    Loaded(Source, Tags),
    Saved(PathBuf),
}

impl App {
    fn start(
        &mut self,
        ui: &Ui,
        status: &str,
        work: impl FnOnce() -> Result<Outcome, String> + Send + 'static,
    ) {
        let (send, receive) = mpsc::channel();
        let ctx = ui.ctx().clone();
        self.status = status.into();
        self.job = Some(receive);
        std::thread::spawn(move || {
            let _ = send.send(work());
            ctx.request_repaint();
        });
    }

    fn load(&mut self, ui: &Ui, source: Source) {
        self.source = None;
        self.tags = Tags::default();
        self.start(ui, "Reading track details…", move || {
            let tags = source.inspect()?;
            Ok(Outcome::Loaded(source, tags))
        });
    }

    fn finish_job(&mut self) {
        let Some(job) = &self.job else { return };
        let result = match job.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("The operation stopped unexpectedly.".into()),
        };
        self.job = None;
        self.status = match result {
            Ok(Outcome::Loaded(source, tags)) => {
                self.source = Some(source);
                self.tags = tags;
                "Check the tags, then save the MP3.".into()
            }
            Ok(Outcome::Saved(path)) => format!("Saved: {}", path.display()),
            Err(error) => format!("Error: {error}"),
        };
    }
}

fn field(ui: &mut Ui, label: &str, value: &mut String) -> egui::Response {
    let label = ui.label(label);
    ui.add(egui::TextEdit::singleline(value).desired_width(f32::INFINITY))
        .labelled_by(label.id)
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        self.finish_job();
        egui::CentralPanel::default().show_inside(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.add_space(6.0);
                ui.heading("MusicGrab");
                ui.label("One track at a time. Use audio you have permission to convert.");
                ui.add_space(8.0);
                ui.add_enabled_ui(self.job.is_none(), |ui| {
                    let url = field(ui, "YouTube link", &mut self.url);
                    if url.changed() {
                        self.source = None;
                        self.tags = Tags::default();
                        self.status.clear();
                    }
                    ui.horizontal_wrapped(|ui| {
                        let ready = !self.url.trim().is_empty();
                        let read = ui.add_enabled(ready, egui::Button::new("Read video details"));
                        if ready
                            && (read.clicked()
                                || (url.lost_focus()
                                    && ui.input(|input| input.key_pressed(egui::Key::Enter))))
                        {
                            match Source::youtube(&self.url) {
                                Ok(source) => self.load(ui, source),
                                Err(error) => self.status = format!("Error: {error}"),
                            }
                        } else if ui.button("Choose audio file…").clicked()
                            && let Some(path) = rfd::FileDialog::new()
                                .set_title("Choose audio file")
                                .pick_file()
                        {
                            self.url.clear();
                            self.load(ui, Source::File(path));
                        }
                    });
                    if let Some(Source::File(path)) = &self.source {
                        ui.label(path.display().to_string());
                    }
                    ui.separator();
                    ui.add_enabled_ui(self.source.is_some(), |ui| {
                        field(ui, "Artist", &mut self.tags.artist);
                        field(ui, "Title", &mut self.tags.title);
                        field(ui, "Album (optional)", &mut self.tags.album);
                    });
                    ui.separator();
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("Choose cover image…").clicked()
                            && let Some(path) = rfd::FileDialog::new()
                                .set_title("Choose cover image")
                                .add_filter(
                                    "Images",
                                    &["jpg", "jpeg", "png", "webp", "bmp", "gif", "tif", "tiff"],
                                )
                                .pick_file()
                        {
                            self.cover = Some(path);
                        }
                        if self.cover.is_some() && ui.button("Remove cover").clicked() {
                            self.cover = None;
                        }
                        ui.label(
                            self.cover
                                .as_ref()
                                .and_then(|path| path.file_name())
                                .map_or_else(
                                    || "No cover (optional)".into(),
                                    |name| name.to_string_lossy(),
                                ),
                        );
                    });
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("Choose output folder…").clicked()
                            && let Some(path) = rfd::FileDialog::new()
                                .set_title("Choose output folder")
                                .pick_folder()
                        {
                            self.folder = Some(path);
                        }
                        ui.label(
                            self.folder.as_ref().map_or_else(
                                || "No folder selected".into(),
                                |p| p.to_string_lossy(),
                            ),
                        );
                    });
                    ui.add_space(8.0);
                    let ready = self.source.is_some()
                        && self.folder.is_some()
                        && !self.tags.title.trim().is_empty();
                    if ui
                        .add_enabled(ready, egui::Button::new(RichText::new("Save MP3").strong()))
                        .clicked()
                        && let (Some(source), Some(folder)) =
                            (self.source.clone(), self.folder.clone())
                    {
                        let (tags, cover) = (self.tags.clone(), self.cover.clone());
                        self.start(ui, "Saving MP3…", move || {
                            source
                                .save(&tags, cover.as_deref(), &folder)
                                .map(Outcome::Saved)
                        });
                    }
                });
                let status = if self.status.is_empty() {
                    "Choose an audio file or read the details of a YouTube video."
                } else {
                    &self.status
                };
                ui.label(status);
            });
        });
    }
}

fn main() -> eframe::Result {
    #[cfg(all(windows, feature = "bundled-windows"))]
    let _tools = match music::install_tools() {
        Ok(tools) => tools,
        Err(error) => {
            if std::env::args_os()
                .nth(1)
                .is_some_and(|arg| arg == "--self-test")
            {
                panic!("Could not unpack bundled tools: {error}");
            }
            rfd::MessageDialog::new()
                .set_title("MusicGrab")
                .set_description(format!("Could not unpack bundled tools: {error}"))
                .set_level(rfd::MessageLevel::Error)
                .show();
            return Ok(());
        }
    };
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--self-test")
    {
        music::smoke::bundled();
        return Ok(());
    }
    eframe::run_native(
        "MusicGrab",
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_inner_size([500.0, 445.0])
                .with_min_inner_size([320.0, 280.0]),
            ..Default::default()
        },
        Box::new(|_| {
            let folder = std::env::home_dir()
                .map(|p| p.join("Music"))
                .filter(|p| p.is_dir());
            Ok(Box::new(App {
                folder,
                ..App::default()
            }))
        }),
    )
}
