use crate::audio::{DeviceInfo, RouteConfig, RouteController, RouteState, enumerate_devices};
use crate::builtin_ui;
use crate::i18n::{Key, Locale, Message};
use crate::parameters::{self, Drafts};
use crate::settings::{self, Category, Section};
use crate::theme;
use eframe::egui;
use mixdock_core::{BuiltinKind, FilterSlot, FilterSource, PluginKind, RouteMode};
use mixdock_zg::{Inspection, Parameter, Session, SessionState, transaction::ParameterKey};
use std::{
    collections::{BTreeSet, HashMap},
    path::PathBuf,
};
use vst_audio::{Host, PluginDescriptor, PluginFormat};
use wasapi::Direction;

#[derive(Clone, Copy, Eq, PartialEq)]
enum Page {
    Audio,
    Zg01,
    Soundboard,
}

#[derive(Clone, Copy)]
enum DeviceAction {
    Save,
    Revert,
}

pub struct MixDockApp {
    locale: Locale,
    page: Page,
    captures: Vec<DeviceInfo>,
    renders: Vec<DeviceInfo>,
    capture_id: String,
    render_id: String,
    device_status: Option<Message>,
    sample_rate: u32,
    quantum: u32,
    route_mode: RouteMode,
    shared_route: bool,
    route: Option<RouteController>,
    worker_path: PathBuf,
    filters: Vec<FilterSlot>,
    next_filter_id: u64,
    new_plugin_path: String,
    new_plugin_kind: PluginKind,
    filter_status: HashMap<u64, Message>,
    zg_path: String,
    zg_status: Option<Message>,
    zg_inspection: Option<Inspection>,
    zg_session: Option<Session>,
    zg_search: String,
    selected_parameter: Option<u16>,
    drafts: Drafts,
    settings_category: Category,
    settings_section: Option<Section>,
    modified_only: bool,
    selected_bank: u16,
    editing_key: Option<ParameterKey>,
    requested_reads: BTreeSet<ParameterKey>,
    device_action: Option<(DeviceAction, u64)>,
    show_licenses: bool,
    soundboard: crate::soundboard_ui::SoundboardUi,
}

impl MixDockApp {
    pub fn new() -> Self {
        let worker_path = std::env::current_exe()
            .unwrap_or_else(|_| PathBuf::from("mixdock.exe"))
            .with_file_name("mixdock-vst-worker.exe");
        let mut app = Self {
            locale: Locale::system(),
            page: Page::Audio,
            captures: Vec::new(),
            renders: Vec::new(),
            capture_id: String::new(),
            render_id: String::new(),
            device_status: None,
            sample_rate: 48_000,
            quantum: 128,
            route_mode: RouteMode::Filtered,
            shared_route: false,
            route: None,
            worker_path,
            filters: Vec::new(),
            next_filter_id: 1,
            new_plugin_path: String::new(),
            new_plugin_kind: PluginKind::Vst3,
            filter_status: HashMap::new(),
            zg_path: find_zg_dll()
                .map(|path| path.display().to_string())
                .unwrap_or_default(),
            zg_status: None,
            zg_inspection: None,
            zg_session: None,
            zg_search: String::new(),
            selected_parameter: None,
            drafts: Drafts::default(),
            settings_category: Category::Mic,
            settings_section: None,
            modified_only: false,
            selected_bank: 0,
            editing_key: None,
            requested_reads: BTreeSet::new(),
            device_action: None,
            show_licenses: false,
            soundboard: crate::soundboard_ui::SoundboardUi::new(),
        };
        app.refresh_devices();
        app
    }

    fn refresh_devices(&mut self) {
        match (
            enumerate_devices(Direction::Capture),
            enumerate_devices(Direction::Render),
        ) {
            (Ok(captures), Ok(renders)) => {
                self.captures = captures;
                self.renders = renders;
                if !self
                    .captures
                    .iter()
                    .any(|device| device.id == self.capture_id)
                {
                    self.capture_id = preferred_device(&self.captures)
                        .map(|device| device.id.clone())
                        .unwrap_or_default();
                }
                if !self
                    .renders
                    .iter()
                    .any(|device| device.id == self.render_id)
                {
                    self.render_id = preferred_device(&self.renders)
                        .map(|device| device.id.clone())
                        .unwrap_or_default();
                }
                self.device_status = Some(Message::new(
                    Key::DevicesFound,
                    vec![
                        self.captures.len().to_string(),
                        self.renders.len().to_string(),
                    ],
                ));
            }
            (capture, render) => {
                self.device_status = Some(Message::new(
                    Key::DiscoveryFailed,
                    vec![
                        capture
                            .err()
                            .map(|error| error.to_string())
                            .unwrap_or_else(|| "OK".into()),
                        render
                            .err()
                            .map(|error| error.to_string())
                            .unwrap_or_else(|| "OK".into()),
                    ],
                ));
            }
        }
    }

    fn add_filter(&mut self) {
        let path = self.new_plugin_path.trim();
        if path.is_empty() {
            return;
        }
        let name = PathBuf::from(path)
            .file_stem()
            .and_then(|name| name.to_str())
            .unwrap_or("Plugin")
            .to_owned();
        self.filters.push(FilterSlot {
            id: self.next_filter_id,
            name,
            source: FilterSource::Plugin {
                path: path.to_owned(),
                kind: self.new_plugin_kind,
                class_id: None,
            },
            enabled: true,
        });
        self.next_filter_id += 1;
        self.new_plugin_path.clear();
    }

    fn probe_filter(&mut self, index: usize) {
        let Some(slot) = self.filters.get_mut(index) else {
            return;
        };
        let FilterSource::Plugin {
            path,
            kind,
            class_id,
        } = &mut slot.source
        else {
            return;
        };
        let format = match kind {
            PluginKind::Vst2 => PluginFormat::Vst2,
            PluginKind::Vst3 => PluginFormat::Vst3,
        };
        let plugin_path = absolute_path(path);
        let descriptor = PluginDescriptor::new(&plugin_path, format);
        let host = Host::new(&self.worker_path);
        match host.scan(&descriptor) {
            Ok(classes) => {
                if *kind == PluginKind::Vst3 {
                    *class_id = classes.first().map(|class| class.id);
                }
                let names = classes
                    .iter()
                    .map(|class| class.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                self.filter_status.insert(
                    slot.id,
                    if names.is_empty() {
                        Message::new(Key::ScanSuccess, vec![])
                    } else {
                        Message::new(Key::Classes, vec![names])
                    },
                );
            }
            Err(error) => {
                self.filter_status.insert(
                    slot.id,
                    Message::new(Key::ScanFailed, vec![error.to_string()]),
                );
            }
        }
    }

    fn start_route(&mut self) {
        if let Some(mut route) = self.route.take() {
            route.stop();
        }
        self.route = Some(RouteController::start(RouteConfig {
            capture_id: self.capture_id.clone(),
            render_id: self.render_id.clone(),
            worker: self.worker_path.clone(),
            sample_rate: self.sample_rate,
            quantum: self.quantum,
            channels: 2,
            shared: self.shared_route,
            mode: self.route_mode,
            filters: self.filters.clone(),
        }));
    }

    fn stop_route(&mut self) {
        if let Some(mut route) = self.route.take() {
            route.stop();
        }
    }

    fn inspect_zg(&mut self) {
        if !self.close_zg() {
            return;
        }
        self.zg_session = None;
        self.drafts.clear();
        self.selected_parameter = None;
        self.editing_key = None;
        self.selected_bank = 0;
        self.requested_reads.clear();
        self.device_action = None;
        match mixdock_zg::inspect(self.zg_path.trim()) {
            Ok(inspection) => {
                self.zg_status = Some(Message::new(
                    Key::CatalogueReady,
                    vec![inspection.parameters.len().to_string()],
                ));
                self.zg_inspection = Some(inspection);
            }
            Err(error) => {
                self.zg_inspection = None;
                self.zg_status = Some(Message::new(Key::InspectFailed, vec![error.to_string()]));
            }
        }
    }

    fn connect_zg(&mut self) {
        if !self.close_zg() {
            return;
        }
        match Session::connect(self.zg_path.trim()) {
            Ok(session) => {
                self.zg_status = Some(Message::new(Key::Connected, vec![]));
                self.zg_session = Some(session);
                self.drafts.clear();
                self.editing_key = None;
                self.selected_bank = 0;
                self.requested_reads.clear();
                self.device_action = None;
            }
            Err(error) => {
                self.zg_session = None;
                self.zg_status = Some(if matches!(error, mixdock_zg::ZgError::NotReady) {
                    Message::new(Key::NotReady, vec![])
                } else {
                    Message::new(Key::ConnectionFailed, vec![error.to_string()])
                });
            }
        }
    }

    fn close_zg(&mut self) -> bool {
        if let Some(mut session) = self.zg_session.take()
            && let Err(error) = session.shutdown()
        {
            self.zg_status = Some(Message::new(Key::RevertFailed, vec![error.to_string()]));
            return false;
        }
        self.zg_session = None;
        true
    }

    fn audio_page(&mut self, ui: &mut egui::Ui) {
        let locale = self.locale;
        let t = |key| locale.text(key);
        let telemetry = self.route.as_ref().map(RouteController::telemetry);
        let active = telemetry
            .as_ref()
            .is_some_and(|value| matches!(value.state, RouteState::Starting | RouteState::Running));
        theme::card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                theme::badge(ui, t(Key::SignalPath), theme::SILVER);
                theme::badge(
                    ui,
                    t(if self.shared_route {
                        Key::Shared
                    } else {
                        Key::Exclusive
                    }),
                    theme::SECONDARY,
                );
            });
            theme::title(ui, t(Key::HeroTitle), t(Key::HeroDescription));
            ui.horizontal_wrapped(|ui| {
                if theme::primary(ui, !active, t(Key::Start)).clicked() {
                    self.start_route();
                }
                if ui
                    .add_enabled(active, egui::Button::new(t(Key::Stop)))
                    .clicked()
                {
                    self.stop_route();
                }
                ui.label(
                    egui::RichText::new(if active {
                        t(Key::Active)
                    } else {
                        t(Key::Inactive)
                    })
                    .color(theme::MUTED),
                );
            });
        });
        ui.add_space(8.0);
        theme::card(ui, |ui| {
            theme::title(ui, t(Key::AudioRoute), t(Key::RouteDescription));
            ui.horizontal_wrapped(|ui| {
                if ui.button(t(Key::Refresh)).clicked() {
                    self.refresh_devices();
                }
                if let Some(status) = &self.device_status {
                    ui.weak(status.text(locale));
                }
            });
            endpoint_combo(
                ui,
                t(Key::Capture),
                &self.captures,
                &mut self.capture_id,
                locale,
            );
            endpoint_combo(
                ui,
                t(Key::Render),
                &self.renders,
                &mut self.render_id,
                locale,
            );
            ui.horizontal_wrapped(|ui| {
                ui.label(t(Key::SampleRate));
                ui.add(
                    egui::DragValue::new(&mut self.sample_rate)
                        .range(8_000..=192_000)
                        .suffix(" Hz"),
                );
                ui.label(t(Key::Quantum));
                ui.add(egui::DragValue::new(&mut self.quantum).range(16..=2048));
            });
            ui.horizontal_wrapped(|ui| {
                for (mode, name) in [
                    (RouteMode::HardBypass, t(Key::HardBypass)),
                    (RouteMode::CompensatedBypass, t(Key::Compensated)),
                    (RouteMode::Filtered, t(Key::Filtered)),
                ] {
                    if theme::pill(ui, self.route_mode == mode, name).clicked() {
                        self.route_mode = mode;
                    }
                }
            });
            ui.weak(t(Key::RestartHint));
            ui.checkbox(&mut self.shared_route, t(Key::ShareOutput))
                .on_hover_text(t(Key::ShareOutputHint));
        });
        ui.add_space(8.0);
        theme::card(ui, |ui| {
            theme::title(ui, t(Key::FilterChain), t(Key::FilterDescription));
            ui.menu_button(t(Key::AddBuiltin), |ui| {
                for kind in BuiltinKind::ALL {
                    if ui.button(builtin_ui::name(kind, locale)).clicked() {
                        self.filters.push(FilterSlot {
                            id: self.next_filter_id,
                            name: String::new(),
                            enabled: true,
                            source: FilterSource::Builtin(kind.default_config()),
                        });
                        self.next_filter_id += 1;
                        ui.close();
                    }
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.new_plugin_path)
                        .hint_text(t(Key::PluginPath))
                        .desired_width((ui.available_width() - 240.0).max(200.0)),
                );
                ui.radio_value(&mut self.new_plugin_kind, PluginKind::Vst2, "VST2");
                ui.radio_value(&mut self.new_plugin_kind, PluginKind::Vst3, "VST3");
                if ui.button(t(Key::AddPlugin)).clicked() {
                    self.add_filter();
                }
            });
            if self.filters.is_empty() {
                ui.add_space(12.0);
                ui.label(
                    egui::RichText::new(t(Key::EmptyChain))
                        .strong()
                        .color(theme::SILVER),
                );
                ui.weak(t(Key::EmptyChainHint));
            }

            let mut move_up = None;
            let mut move_down = None;
            let mut remove = None;
            let mut probe = None;
            let filter_count = self.filters.len();
            for (index, slot) in self.filters.iter_mut().enumerate() {
                egui::Frame::new()
                    .fill(egui::Color32::from_white_alpha(5))
                    .corner_radius(12)
                    .inner_margin(12)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            ui.checkbox(&mut slot.enabled, "");
                            let (name, format) = match &slot.source {
                                FilterSource::Builtin(settings) => {
                                    (builtin_ui::name(settings.kind(), locale), t(Key::Builtin))
                                }
                                FilterSource::Plugin { kind, .. } => (
                                    slot.name.as_str(),
                                    match kind {
                                        PluginKind::Vst2 => "VST2",
                                        PluginKind::Vst3 => "VST3",
                                    },
                                ),
                            };
                            ui.label(
                                egui::RichText::new(format!("{}. {name}", index + 1)).strong(),
                            );
                            ui.weak(format);
                            if ui.small_button(t(Key::Up)).clicked() && index > 0 {
                                move_up = Some(index);
                            }
                            if ui.small_button(t(Key::Down)).clicked() && index + 1 < filter_count {
                                move_down = Some(index);
                            }
                            if matches!(slot.source, FilterSource::Plugin { .. })
                                && ui.small_button(t(Key::Probe)).clicked()
                            {
                                probe = Some(index);
                            }
                            if ui.small_button(t(Key::Remove)).clicked() {
                                remove = Some(index);
                            }
                        });
                        match &mut slot.source {
                            FilterSource::Plugin { path, .. } => {
                                ui.small(path.as_str());
                            }
                            FilterSource::Builtin(settings) => {
                                ui.push_id(slot.id, |ui| {
                                    egui::CollapsingHeader::new(t(Key::FilterSettings))
                                        .default_open(true)
                                        .show(ui, |ui| {
                                            builtin_ui::controls(ui, settings, locale);
                                        });
                                });
                            }
                        }
                        if let Some(status) = self.filter_status.get(&slot.id) {
                            ui.small(status.text(locale));
                        }
                    });
            }
            if let Some(index) = move_up {
                self.filters.swap(index, index - 1);
            }
            if let Some(index) = move_down {
                self.filters.swap(index, index + 1);
            }
            if let Some(index) = remove {
                let id = self.filters.remove(index).id;
                self.filter_status.remove(&id);
            }
            if let Some(index) = probe {
                self.probe_filter(index);
            }
            ui.collapsing(t(Key::Technical), |ui| {
                ui.small(locale.format(Key::Worker, &[self.worker_path.display().to_string()]));
            });
        });
        if let Some(value) = telemetry {
            ui.add_space(8.0);
            theme::card(ui, |ui| {
                theme::title(ui, t(Key::Health), t(Key::HealthDescription));
                egui::Grid::new("route-telemetry").show(ui, |ui| {
                    ui.label(t(Key::State));
                    ui.label(t(match value.state {
                        RouteState::Stopped => Key::Stopped,
                        RouteState::Starting => Key::Starting,
                        RouteState::Running => Key::Running,
                        RouteState::Failed => Key::Failed,
                    }));
                    ui.end_row();
                    ui.label(t(Key::Callbacks));
                    ui.label(value.callbacks.to_string());
                    ui.end_row();
                    ui.label(t(Key::Frames));
                    ui.label(value.frames.to_string());
                    ui.end_row();
                    ui.label(t(Key::PipelineLatency));
                    ui.label(locale.format(Key::FrameCount, &[value.latency_frames.to_string()]));
                    ui.end_row();
                    ui.label(t(Key::Fallbacks));
                    ui.label(value.plugin_fallbacks.to_string());
                    ui.end_row();
                    ui.label(t(Key::InvalidSamples));
                    ui.label(value.invalid_samples.to_string());
                    ui.end_row();
                    ui.label(t(Key::ClippedSamples));
                    ui.label(value.clipped_samples.to_string());
                    ui.end_row();
                    ui.label(t(Key::Xruns));
                    ui.label(value.xruns.to_string());
                    ui.end_row();
                });
                if !value.error.is_empty() {
                    ui.colored_label(egui::Color32::LIGHT_RED, t(Key::RouteError));
                    ui.colored_label(egui::Color32::LIGHT_RED, value.error);
                }
            });
        }
    }

    fn zg_page(&mut self, ui: &mut egui::Ui) {
        let locale = self.locale;
        let t = |key| locale.text(key);
        let has_catalogue = self.zg_inspection.is_some();
        let live = self.zg_session.as_ref().map(Session::state);
        if let Some(state) = &live {
            self.observe_device_action(state);
        }
        theme::card(ui, |ui| {
            if has_catalogue {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        egui::RichText::new(t(Key::Management)).font(crate::fonts::heading(21.0)),
                    );
                    if ui.button(t(Key::Connect)).clicked() {
                        self.connect_zg();
                    }
                    if self.zg_session.is_some() && ui.button(t(Key::Disconnect)).clicked() {
                        self.close_zg();
                    }
                });
                ui.collapsing(t(Key::CatalogueSource), |ui| {
                    self.catalogue_source(ui);
                });
            } else {
                theme::badge(ui, t(Key::DeviceControl), theme::SECONDARY);
                theme::title(ui, t(Key::Management), t(Key::ManagementDescription));
                self.catalogue_source(ui);
            }
            if let Some(status) = &self.zg_status {
                ui.horizontal_wrapped(|ui| {
                    ui.label(status.text(locale));
                    if has_catalogue && self.zg_session.is_none() {
                        ui.colored_label(theme::SECONDARY, t(Key::Offline));
                    }
                });
            }
            if let Some(state) = &live {
                self.device_toolbar(ui, state);
            }
            if !has_catalogue {
                ui.collapsing(t(Key::SupportedApi), |ui| {
                    ui.weak(t(Key::SupportedApiHint));
                });
            }
        });
        let Some(inspection) = &self.zg_inspection else {
            ui.add_space(8.0);
            theme::card(ui, |ui| {
                theme::title(ui, t(Key::GetToKnow), t(Key::InspectHint));
            });
            return;
        };

        let catalogue = inspection.parameters.clone();
        ui.add_space(8.0);
        theme::card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(t(Key::Search));
                ui.add(
                    egui::TextEdit::singleline(&mut self.zg_search)
                        .hint_text(t(Key::SearchHint))
                        .desired_width(280.0),
                );
                if ui.button(t(Key::Clear)).clicked() {
                    self.zg_search.clear();
                    self.settings_section = None;
                    self.modified_only = false;
                }
                ui.checkbox(&mut self.modified_only, t(Key::ModifiedOnly));
            });
            if ui.available_width() < 900.0 {
                ui.horizontal_wrapped(|ui| {
                    let previous = self.settings_category;
                    egui::ComboBox::from_id_salt("settings-category")
                        .selected_text(self.settings_category.label(locale))
                        .width(205.0)
                        .show_ui(ui, |ui| {
                            for category in Category::ALL {
                                ui.selectable_value(
                                    &mut self.settings_category,
                                    category,
                                    category.label(locale),
                                );
                            }
                        })
                        .response
                        .on_hover_text(t(Key::Category));
                    if previous != self.settings_category {
                        self.settings_section = None;
                        self.zg_search.clear();
                    }
                    let previous = self.settings_section;
                    egui::ComboBox::from_id_salt("settings-section")
                        .selected_text(
                            self.settings_section
                                .map(|s| s.label(locale))
                                .unwrap_or(t(Key::AllSections)),
                        )
                        .width(240.0)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut self.settings_section,
                                None,
                                t(Key::AllSections),
                            );
                            for section in Section::ALL
                                .into_iter()
                                .filter(|s| s.category() == self.settings_category)
                            {
                                let count = catalogue
                                    .iter()
                                    .filter(|p| settings::section(p.id) == section)
                                    .count();
                                if count > 0 {
                                    ui.selectable_value(
                                        &mut self.settings_section,
                                        Some(section),
                                        format!("{}  {count}", section.label(locale)),
                                    );
                                }
                            }
                        })
                        .response
                        .on_hover_text(t(Key::Section));
                    if previous != self.settings_section {
                        self.zg_search.clear();
                    }
                });
            } else {
                ui.horizontal_wrapped(|ui| {
                    for category in Category::ALL {
                        if theme::pill(
                            ui,
                            self.settings_category == category,
                            category.label(locale),
                        )
                        .clicked()
                        {
                            self.settings_category = category;
                            self.settings_section = None;
                            self.zg_search.clear();
                        }
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    if theme::pill(ui, self.settings_section.is_none(), t(Key::AllSections))
                        .clicked()
                    {
                        self.settings_section = None;
                    }
                    for section in Section::ALL
                        .into_iter()
                        .filter(|s| s.category() == self.settings_category)
                    {
                        let count = catalogue
                            .iter()
                            .filter(|p| settings::section(p.id) == section)
                            .count();
                        if count > 0
                            && theme::pill(
                                ui,
                                self.settings_section == Some(section),
                                &format!("{}  {count}", section.label(locale)),
                            )
                            .clicked()
                        {
                            self.settings_section = Some(section);
                            self.zg_search.clear();
                        }
                    }
                });
            }
            ui.weak(t(if self.settings_category == Category::Advanced {
                Key::AdvancedHint
            } else {
                Key::StructureHint
            }));
        });
        let searching = !self.zg_search.trim().is_empty();
        let mut matching = catalogue
            .into_iter()
            .filter(|parameter| {
                let section = settings::section(parameter.id);
                (searching
                    || (section.category() == self.settings_category
                        && self
                            .settings_section
                            .is_none_or(|selected| selected == section)))
                    && settings::matches(parameter, &self.zg_search)
                    && (!self.modified_only || self.drafts.modified(parameter.id))
            })
            .collect::<Vec<_>>();
        matching.sort_by_key(settings::order);
        if !matching
            .iter()
            .any(|parameter| Some(parameter.id) == self.selected_parameter)
        {
            self.selected_parameter = matching.first().map(|parameter| parameter.id);
        }
        ui.add_space(8.0);
        if ui.available_width() >= 940.0 {
            ui.columns(2, |columns| {
                self.parameter_list(&mut columns[0], &matching);
                self.parameter_editor(&mut columns[1]);
            });
        } else {
            self.parameter_editor(ui);
            ui.add_space(8.0);
            self.parameter_list(ui, &matching);
        }
    }

    fn observe_device_action(&mut self, state: &SessionState) {
        if let Some((action, generation)) = self.device_action
            && state.generation > generation
            && !state.busy
            && state.inflight.is_empty()
        {
            self.zg_status = Some(match &state.error {
                Some(error) => Message::new(
                    match action {
                        DeviceAction::Save => Key::SaveFailed,
                        DeviceAction::Revert => Key::RevertFailed,
                    },
                    vec![error.clone()],
                ),
                None => Message::new(
                    match action {
                        DeviceAction::Save => Key::DeviceSaved,
                        DeviceAction::Revert => Key::DeviceReverted,
                    },
                    vec![],
                ),
            });
            self.device_action = None;
        }
    }

    fn device_toolbar(&mut self, ui: &mut egui::Ui, state: &SessionState) {
        let locale = self.locale;
        let t = |key| locale.text(key);
        ui.weak(t(Key::LivePreviewHint));
        ui.horizontal_wrapped(|ui| {
            let settled = state.connected
                && !state.busy
                && state.inflight.is_empty()
                && self.device_action.is_none();
            let dirty = !state.pending.is_empty();
            let certain = state.pending.values().all(|change| !change.uncertain);
            if theme::primary(ui, settled && dirty && certain, t(Key::SaveDevice)).clicked()
                && let Some(session) = &self.zg_session
            {
                match session.save() {
                    Ok(()) => self.device_action = Some((DeviceAction::Save, state.generation)),
                    Err(error) => {
                        self.zg_status =
                            Some(Message::new(Key::SaveFailed, vec![error.to_string()]))
                    }
                }
            }
            if ui
                .add_enabled(settled && dirty, egui::Button::new(t(Key::RevertDevice)))
                .clicked()
                && let Some(session) = &self.zg_session
            {
                match session.revert() {
                    Ok(()) => self.device_action = Some((DeviceAction::Revert, state.generation)),
                    Err(error) => {
                        self.zg_status =
                            Some(Message::new(Key::RevertFailed, vec![error.to_string()]))
                    }
                }
            }
            ui.label(locale.format(Key::UnsavedCount, &[state.pending.len().to_string()]));
            if state.busy || !state.inflight.is_empty() {
                ui.spinner();
                ui.label(t(Key::Synchronizing));
            }
            if !state.connected {
                ui.label(t(Key::DeviceDisconnected));
            }
        });
        if let Some(error) = &state.error {
            ui.colored_label(ui.visuals().error_fg_color, t(Key::DeviceOperationFailed));
            ui.small(error);
        }
        if state.pending.values().any(|change| change.uncertain) {
            ui.colored_label(ui.visuals().warn_fg_color, t(Key::UncertainPreview));
        }
    }

    fn catalogue_source(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label("DLL");
            ui.add(
                egui::TextEdit::singleline(&mut self.zg_path)
                    .desired_width((ui.available_width() - 105.0).clamp(200.0, 700.0)),
            )
            .on_hover_text(&self.zg_path);
            if ui.button(self.locale.text(Key::Inspect)).clicked() {
                self.inspect_zg();
            }
        });
    }

    fn parameter_list(&mut self, ui: &mut egui::Ui, matching: &[Parameter]) {
        let locale = self.locale;
        theme::card(ui, |ui| {
            theme::title(
                ui,
                locale.text(Key::ParameterLibrary),
                &locale.format(Key::Results, &[matching.len().to_string()]),
            );
            if matching.is_empty() {
                ui.weak(locale.text(Key::NoResults));
            }
            egui::ScrollArea::vertical()
                .id_salt("parameter-list")
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
                .max_height(440.0)
                .auto_shrink([false, false])
                .show_rows(ui, 56.0, matching.len(), |ui, rows| {
                    for row in rows {
                        let parameter = &matching[row];
                        let selected = self.selected_parameter == Some(parameter.id);
                        let title = parameters::friendly_name(locale, parameter);
                        let marker = if self.drafts.modified(parameter.id) {
                            "* "
                        } else {
                            ""
                        };
                        if theme::list_item(
                            ui,
                            selected,
                            &format!("{marker}{title}"),
                            &format!(
                                "{}   ·   ID {}",
                                settings::section(parameter.id).breadcrumb(locale),
                                parameter.id
                            ),
                        )
                        .on_hover_text(&parameter.name)
                        .clicked()
                        {
                            self.selected_parameter = Some(parameter.id);
                        }
                    }
                });
        });
    }

    fn parameter_editor(&mut self, ui: &mut egui::Ui) {
        let locale = self.locale;
        let t = |key| locale.text(key);
        let Some(parameter) = self.selected_parameter_data().cloned() else {
            theme::card(ui, |ui| {
                theme::title(ui, t(Key::ChooseParameter), t(Key::ChooseParameterHint))
            });
            return;
        };
        let state = self.zg_session.as_ref().map(Session::state);
        theme::card(ui, |ui| {
            ui.weak(settings::section(parameter.id).breadcrumb(locale));
            theme::title(
                ui,
                &parameters::friendly_name(locale, &parameter),
                &format!("{}   ·   ID {}", parameter.name, parameter.id),
            );
            let banks = state
                .as_ref()
                .and_then(|s| s.banks.get(&parameter.id))
                .copied()
                .unwrap_or(1);
            self.selected_bank = self.selected_bank.min(banks.saturating_sub(1));
            if banks > 1 {
                ui.horizontal(|ui| {
                    ui.label(t(Key::Bank));
                    egui::ComboBox::from_id_salt("parameter-bank")
                        .selected_text(
                            locale.format(Key::BankNumber, &[(self.selected_bank + 1).to_string()]),
                        )
                        .show_ui(ui, |ui| {
                            for bank in 0..banks {
                                ui.selectable_value(
                                    &mut self.selected_bank,
                                    bank,
                                    locale.format(Key::BankNumber, &[(bank + 1).to_string()]),
                                );
                            }
                        });
                });
            }
            let key = ParameterKey::new(parameter.id, self.selected_bank);
            let mut just_requested = false;
            if self.editing_key != Some(key) {
                self.editing_key = Some(key);
                if state.is_some() {
                    self.drafts.remove(parameter.id);
                    self.requested_reads.remove(&key);
                }
            }
            if let Some(state) = &state {
                if state.connected
                    && !self.requested_reads.contains(&key)
                    && let Some(session) = &self.zg_session
                {
                    match session.request_read(key.id, key.index) {
                        Ok(()) => {
                            self.requested_reads.insert(key);
                            just_requested = true;
                        }
                        Err(error) => {
                            self.zg_status =
                                Some(Message::new(Key::ReadFailed, vec![error.to_string()]))
                        }
                    }
                }
                if !state.inflight.contains(&key) && !just_requested {
                    if let Some(change) = state.pending.get(&key).filter(|change| change.uncertain)
                    {
                        if let Some(&requested) = state.requested.get(&key) {
                            self.drafts
                                .record_live(&parameter, requested, change.original);
                            self.drafts.get(&parameter).last_read = state.values.get(&key).copied();
                        }
                    } else if let Some(&value) = state.values.get(&key) {
                        let baseline = state.pending.get(&key).map(|c| c.original).unwrap_or(value);
                        self.drafts.record_live(&parameter, value, baseline);
                    }
                }
            }
            let connected = state.as_ref().is_some_and(|s| s.connected);
            let known = state
                .as_ref()
                .is_some_and(|s| s.values.contains_key(&key) || s.pending.contains_key(&key));
            let busy = state.as_ref().is_some_and(|s| s.busy);
            let can_edit = state.is_none() || (connected && known && !just_requested && !busy);
            if state.is_none() || known {
                let before = self.drafts.get(&parameter).value;
                ui.add_enabled_ui(can_edit, |ui| {
                    parameters::controls(ui, &parameter, self.drafts.get(&parameter), locale)
                });
                let value = self.drafts.get(&parameter).value;
                if value != before
                    && parameters::can_preview(&parameter, value, connected, known)
                    && let Some(session) = &self.zg_session
                    && let Err(error) = session.preview(key.id, key.index, value)
                {
                    self.zg_status =
                        Some(Message::new(Key::PreviewFailed, vec![error.to_string()]));
                }
            } else {
                ui.label(t(Key::ReadWaiting));
            }
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(connected && !busy, egui::Button::new(t(Key::Read)))
                    .clicked()
                    && let Some(session) = &self.zg_session
                    && let Err(error) = session.request_read(key.id, key.index)
                {
                    self.zg_status = Some(Message::new(Key::ReadFailed, vec![error.to_string()]));
                }
                if state
                    .as_ref()
                    .is_some_and(|s| s.pending.get(&key).is_some_and(|c| c.uncertain))
                    && ui
                        .add_enabled(connected && !busy, egui::Button::new(t(Key::RetryPreview)))
                        .clicked()
                    && let Some(session) = &self.zg_session
                    && let Err(error) =
                        session.preview(key.id, key.index, self.drafts.get(&parameter).value)
                {
                    self.zg_status =
                        Some(Message::new(Key::PreviewFailed, vec![error.to_string()]));
                }
                if just_requested || state.as_ref().is_some_and(|s| s.inflight.contains(&key)) {
                    ui.spinner();
                    ui.label(t(Key::Synchronizing));
                }
            });
            if !connected {
                theme::badge(ui, t(Key::Offline), theme::SECONDARY);
                ui.weak(t(Key::OfflineHint));
            }
        });
    }

    fn selected_parameter_data(&self) -> Option<&Parameter> {
        let id = self.selected_parameter?;
        self.zg_inspection.as_ref()?.parameter(id)
    }
}

impl Drop for MixDockApp {
    fn drop(&mut self) {
        self.stop_route();
        self.soundboard.shutdown();
        if let Some(session) = self.zg_session.as_mut() {
            let _ = session.shutdown();
        }
    }
}

fn absolute_path(path: impl AsRef<std::path::Path>) -> PathBuf {
    let path = path.as_ref();
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|directory| directory.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    }
}

impl eframe::App for MixDockApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(250));
        egui::CentralPanel::default().show(ui, |ui| {
            theme::background(ui);
            egui::Frame::new().inner_margin(20).show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new("MixDock").font(crate::fonts::heading(28.0)));
                    ui.add_space(18.0);
                    if theme::pill(
                        ui,
                        self.page == Page::Audio,
                        self.locale.text(Key::AudioTab),
                    )
                    .clicked()
                    {
                        self.page = Page::Audio;
                    }
                    if theme::pill(ui, self.page == Page::Zg01, "ZG01").clicked() {
                        self.page = Page::Zg01;
                    }
                    if theme::pill(
                        ui,
                        self.page == Page::Soundboard,
                        self.locale.text(Key::Soundboard),
                    )
                    .clicked()
                    {
                        self.page = Page::Soundboard;
                    }
                    ui.add_space(12.0);
                    egui::ComboBox::from_id_salt("language")
                        .selected_text(match self.locale {
                            Locale::English => "English",
                            Locale::Japanese => "日本語",
                        })
                        .width(110.0)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.locale, Locale::Japanese, "日本語");
                            ui.selectable_value(&mut self.locale, Locale::English, "English");
                        })
                        .response
                        .on_hover_text(self.locale.text(Key::Language));
                    if ui.button(self.locale.text(Key::Licenses)).clicked() {
                        self.show_licenses = true;
                    }
                });
                ui.add_space(18.0);
                egui::ScrollArea::vertical()
                    .id_salt("page-scroll")
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        match self.page {
                            Page::Audio => self.audio_page(ui),
                            Page::Zg01 => self.zg_page(ui),
                            Page::Soundboard => {
                                self.soundboard.show(ui, self.locale, &self.renders)
                            }
                        }
                        ui.add_space(16.0);
                    });
            });
        });
        egui::Window::new(self.locale.text(Key::Licenses))
            .open(&mut self.show_licenses)
            .default_width(560.0)
            .vscroll(true)
            .show(ui.ctx(), crate::fonts::licenses);
    }
}

fn preferred_device(devices: &[DeviceInfo]) -> Option<&DeviceInfo> {
    devices
        .iter()
        .find(|device| device.name.to_ascii_lowercase().contains("zg01"))
        .or_else(|| devices.first())
}

fn find_zg_dll() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(executable) = std::env::current_exe()
        && let Some(directory) = executable.parent()
    {
        candidates.push(directory.join("MemAPI_ZG01.dll"));
    }
    for variable in ["ProgramFiles", "ProgramFiles(x86)"] {
        if let Some(root) = std::env::var_os(variable) {
            candidates.push(
                PathBuf::from(root)
                    .join("Yamaha")
                    .join("ZG")
                    .join("MemAPI_ZG01.dll"),
            );
        }
    }
    candidates.into_iter().find(|path| path.is_file())
}

fn endpoint_combo(
    ui: &mut egui::Ui,
    label: &str,
    devices: &[DeviceInfo],
    selected: &mut String,
    locale: Locale,
) {
    let selected_name = devices
        .iter()
        .find(|device| device.id == *selected)
        .map(|device| device.name.as_str())
        .unwrap_or(locale.text(Key::NotSelected));
    egui::ComboBox::from_label(label)
        .width((ui.available_width() - 100.0).clamp(200.0, 680.0))
        .selected_text(selected_name)
        .show_ui(ui, |ui| {
            for device in devices {
                ui.selectable_value(selected, device.id.clone(), &device.name);
            }
        });
}
