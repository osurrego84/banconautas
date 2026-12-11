// Interfaz gráfica de Banconautas.

use crate::codegen;
use crate::curl;
use crate::postman;
use crate::prepare::{self, Prepared, Vars};
use crate::format::{self, BodyFormat};
use crate::history::{self, History};
use crate::http::{self, HttpResponse, SendResult};
use crate::model::*;
use crate::viewer;
use eframe::egui::text::LayoutJob;
use eframe::egui::{self, Align, Color32, Key, Layout, RichText, TextEdit, TextStyle, TextWrapMode};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

const ACCENT: Color32 = Color32::from_rgb(255, 108, 55);
const ERROR_RED: Color32 = Color32::from_rgb(247, 120, 110);

#[derive(PartialEq, Clone, Copy)]
enum Tab {
    Params,
    Auth,
    Headers,
    Body,
}

#[derive(PartialEq, Clone, Copy)]
enum RespTab {
    Body,
    Headers,
    Cookies,
}

#[derive(PartialEq, Eq, Clone, Copy, Hash, Debug)]
enum ViewMode {
    Pretty,
    Raw,
    Preview,
}

#[derive(PartialEq, Clone, Copy)]
enum SideTab {
    Collections,
    History,
}

/// Qué hay abierto en el editor: un request de una colección o una entrada del historial.
#[derive(PartialEq, Clone, Copy, Debug)]
enum Opened {
    Saved(u64, u64),
    History(u64),
}

/// Envío en curso.
struct Pending {
    origin: Opened,
    source: Option<(u64, u64)>,
    request: Request,
    rx: Receiver<SendResult>,
    started: Instant,
}

/// Resultado ya calculado de la vista del body (para no reformatear en cada frame).
struct BodyView {
    /// (entrada, formato, vista, tema oscuro)
    key: (u64, BodyFormat, ViewMode, bool),
    text: String,
    job: Option<LayoutJob>,
    /// "1\n2\n3…" para la columna de números de línea.
    line_numbers: String,
    warning: Option<String>,
    json: Option<serde_json::Value>,
    html: Option<format::HtmlPreview>,
}

enum NameAction {
    NewCollection,
    RenameCollection(u64),
    NewRequest(u64),
    RenameRequest(u64, u64),
}

enum ConfirmAction {
    DeleteCollection(u64),
    DeleteRequest(u64, u64),
    Discard(Opened),
    ClearHistory,
}

#[derive(PartialEq, Clone, Copy)]
enum Target {
    Existing(u64),
    New,
}

struct ImportState {
    text: String,
    target: Target,
    new_collection: String,
    name: String,
}

struct SaveAsState {
    request: Request,
    target: Target,
    new_collection: String,
    name: String,
    /// Si el request guardado pasa a ser el que está abierto en el editor.
    open_after: bool,
}

/// Edición de entornos y variables globales (se trabaja sobre una copia).
struct EnvState {
    envs: Vec<Environment>,
    globals: Vec<KeyValue>,
    /// None = variables globales.
    sel: Option<u64>,
}

/// Ajustes de una colección: variables y autenticación.
struct ColState {
    id: u64,
    name: String,
    variables: Vec<KeyValue>,
    auth: Auth,
    auth_tab: bool,
}

struct CodeState {
    prepared: Prepared,
    lang: codegen::Lang,
    code: String,
}

enum Dialog {
    Name { title: String, value: String, action: NameAction },
    Confirm { message: String, action: ConfirmAction },
    ImportCurl(ImportState),
    SaveAs(SaveAsState),
    Environments(EnvState),
    CollectionSettings(ColState),
    Code(CodeState),
}

enum Action {
    Open(Opened),
    Show(Dialog),
    EditCollection(u64),
    ExportCollection(u64),
    Duplicate(u64, u64),
    SaveHistory(u64),
    DeleteHistory(u64),
}

pub struct BanconautasApp {
    store: Store,
    path: PathBuf,
    history: History,
    history_path: PathBuf,
    opened: Option<Opened>,
    draft: Option<Request>,
    dirty: bool,
    filter: String,
    side_tab: SideTab,
    tab: Tab,
    dialog: Option<Dialog>,
    status: String,
    /// Entrada del historial cuya respuesta se muestra.
    shown: Option<u64>,
    pending: Option<Pending>,
    resp_tab: RespTab,
    view_mode: ViewMode,
    body_format: BodyFormat,
    body_view: Option<BodyView>,
    /// Expandir (true) o contraer (false) todo el árbol JSON en el próximo frame.
    tree_force: Option<bool>,
    dark: bool,
}

/// Ajustes de la app que se guardan junto a los datos.
#[derive(serde::Serialize, serde::Deserialize)]
struct Settings {
    #[serde(default = "default_dark")]
    dark: bool,
}

fn default_dark() -> bool {
    true
}

fn apply_theme(ctx: &egui::Context, dark: bool) {
    let mut dv = egui::Visuals::dark();
    dv.selection.bg_fill = Color32::from_rgb(150, 62, 30);
    dv.hyperlink_color = ACCENT;
    let mut lv = egui::Visuals::light();
    lv.selection.bg_fill = Color32::from_rgb(255, 205, 180);
    lv.hyperlink_color = Color32::from_rgb(200, 70, 20);
    ctx.set_visuals_of(egui::Theme::Dark, dv);
    ctx.set_visuals_of(egui::Theme::Light, lv);
    ctx.set_theme(if dark { egui::ThemePreference::Dark } else { egui::ThemePreference::Light });
}

fn status_color(dark: bool, status: u16) -> Color32 {
    match (status, dark) {
        (200..=299, true) => Color32::from_rgb(107, 221, 154),
        (200..=299, false) => Color32::from_rgb(0, 140, 70),
        (300..=399, true) => Color32::from_rgb(116, 174, 246),
        (300..=399, false) => Color32::from_rgb(0, 90, 190),
        (400..=499, true) => Color32::from_rgb(255, 170, 80),
        (400..=499, false) => Color32::from_rgb(190, 100, 0),
        (_, true) => ERROR_RED,
        (_, false) => Color32::from_rgb(200, 40, 40),
    }
}

fn method_color(dark: bool, method: &str) -> Color32 {
    match (method, dark) {
        ("GET", true) => Color32::from_rgb(107, 221, 154),
        ("GET", false) => Color32::from_rgb(0, 140, 70),
        ("POST", true) => Color32::from_rgb(255, 228, 126),
        ("POST", false) => Color32::from_rgb(170, 115, 0),
        ("PUT", true) => Color32::from_rgb(116, 174, 246),
        ("PUT", false) => Color32::from_rgb(0, 90, 190),
        ("PATCH", true) => Color32::from_rgb(192, 168, 225),
        ("PATCH", false) => Color32::from_rgb(120, 70, 170),
        ("DELETE", true) => Color32::from_rgb(247, 154, 142),
        ("DELETE", false) => Color32::from_rgb(200, 40, 40),
        _ => Color32::GRAY,
    }
}

fn method_label(ui: &mut egui::Ui, method: &str) {
    let short = if method == "DELETE" { "DEL" } else { method };
    ui.add_sized([44.0, 18.0], egui::Label::new(RichText::new(short).small().strong().color(method_color(ui.visuals().dark_mode, method))));
}

fn ensure_trailing(rows: &mut Vec<KeyValue>) {
    if rows.last().is_none_or(|r| !r.is_empty()) {
        rows.push(KeyValue::empty());
    }
}

/// URL sin esquema y recortada, para listas.
fn short_url(url: &str, max: usize) -> String {
    let s = url.split_once("://").map_or(url, |(_, r)| r);
    if s.chars().count() > max {
        format!("{}…", s.chars().take(max).collect::<String>())
    } else if s.is_empty() {
        "(sin URL)".into()
    } else {
        s.to_string()
    }
}

fn build_body_view(id: u64, resp: &HttpResponse, fmt: BodyFormat, mode: ViewMode, font: egui::FontId, dark: bool) -> BodyView {
    let mut v = BodyView {
        key: (id, fmt, mode, dark),
        text: String::new(),
        job: None,
        line_numbers: String::new(),
        warning: None,
        json: None,
        html: None,
    };
    let body = &resp.body;
    let pal = format::palette(dark);
    let pretty_into = |v: &mut BodyView| match format::pretty(fmt, body) {
        Ok(t) => {
            if t.len() <= format::MAX_HIGHLIGHT {
                v.job = Some(format::highlight(fmt, &t, font.clone(), pal));
                let lines = t.lines().count().max(1);
                let width = lines.to_string().len();
                v.line_numbers = (1..=lines).map(|n| format!("{n:>width$}")).collect::<Vec<_>>().join("\n");
            }
            v.text = t;
        }
        Err(e) => {
            v.warning = Some(e);
            v.text = body.clone();
        }
    };
    match (mode, fmt) {
        (ViewMode::Raw, _) => v.text = body.clone(),
        (ViewMode::Pretty, _) | (ViewMode::Preview, BodyFormat::Xml) => pretty_into(&mut v),
        (ViewMode::Preview, BodyFormat::Json) => {
            v.text = body.clone();
            match serde_json::from_str(body) {
                Ok(json) => v.json = Some(json),
                Err(e) => v.warning = Some(format!("No es JSON válido: {e}")),
            }
        }
        (ViewMode::Preview, BodyFormat::Html) => {
            v.text = body.clone();
            v.html = Some(format::html_preview(body));
        }
        (ViewMode::Preview, _) => v.text = body.clone(),
    }
    v
}

/// Recuadro con fondo de "editor de código" que ocupa todo el espacio disponible.
fn code_block(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::canvas(ui.style()).inner_margin(8.0).show(ui, |ui| {
        ui.set_min_size(ui.available_size());
        add_contents(ui);
    });
}

/// Nombre de archivo sin caracteres que Windows no admite.
fn safe_file_name(name: &str) -> String {
    let s: String = name.chars().map(|c| if r#"\/:*?"<>|"#.contains(c) { '_' } else { c }).collect();
    if s.trim().is_empty() { "coleccion".into() } else { s.trim().to_string() }
}

/// Cookies de las cabeceras Set-Cookie: (nombre, valor, atributos).
fn parse_cookies(headers: &[(String, String)]) -> Vec<(String, String, String)> {
    headers
        .iter()
        .filter(|(k, _)| k.eq_ignore_ascii_case("set-cookie"))
        .map(|(_, v)| {
            let mut parts = v.split(';');
            let first = parts.next().unwrap_or("");
            let (name, value) = first.split_once('=').unwrap_or((first, ""));
            let attrs = parts.map(str::trim).filter(|a| !a.is_empty()).collect::<Vec<_>>().join("; ");
            (name.trim().to_string(), value.trim().to_string(), attrs)
        })
        .collect()
}

/// Editor de autenticación. `id` distingue varios editores visibles a la vez.
fn auth_editor(ui: &mut egui::Ui, id: &str, auth: &mut Auth, allow_inherit: bool, inherited: Option<&Auth>) -> bool {
    let mut changed = false;
    let mut kinds = vec![];
    if allow_inherit {
        kinds.push(Auth::Inherit);
    }
    kinds.extend([
        Auth::None,
        Auth::Bearer { token: String::new() },
        Auth::Basic { username: String::new(), password: String::new() },
        Auth::ApiKey { key: String::new(), value: String::new(), in_query: false },
    ]);
    ui.horizontal(|ui| {
        ui.label("Tipo:");
        egui::ComboBox::from_id_salt((id, "auth-type")).width(200.0).selected_text(auth.label()).show_ui(ui, |ui| {
            for k in kinds {
                let same = std::mem::discriminant(auth) == std::mem::discriminant(&k);
                if ui.selectable_label(same, k.label()).clicked() && !same {
                    *auth = k;
                    changed = true;
                }
            }
        });
    });
    ui.add_space(6.0);
    let field = |ui: &mut egui::Ui, label: &str, value: &mut String, secret: bool| {
        ui.label(label);
        let r = ui.add(TextEdit::singleline(value).password(secret).desired_width(360.0).font(TextStyle::Monospace));
        ui.end_row();
        r.changed()
    };
    egui::Grid::new((id, "auth-grid")).num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| match auth {
        Auth::Inherit => {
            ui.weak(format!("Se usa la de la colección: {}", inherited.map_or("Sin autenticación", Auth::label)));
            ui.end_row();
        }
        Auth::None => {
            ui.weak("No se envía autenticación.");
            ui.end_row();
        }
        Auth::Bearer { token } => changed |= field(ui, "Token", token, false),
        Auth::Basic { username, password } => {
            changed |= field(ui, "Usuario", username, false);
            changed |= field(ui, "Contraseña", password, true);
        }
        Auth::ApiKey { key, value, in_query } => {
            changed |= field(ui, "Key", key, false);
            changed |= field(ui, "Value", value, false);
            ui.label("Añadir en");
            egui::ComboBox::from_id_salt((id, "apikey-in"))
                .selected_text(if *in_query { "Query params" } else { "Header" })
                .show_ui(ui, |ui| {
                    changed |= ui.selectable_value(in_query, false, "Header").changed();
                    changed |= ui.selectable_value(in_query, true, "Query params").changed();
                });
            ui.end_row();
        }
    });
    if !matches!(auth, Auth::Inherit | Auth::None) {
        ui.add_space(4.0);
        ui.weak("Puedes usar variables, por ejemplo {{token}}.");
    }
    changed
}

/// Abre el body en el navegador del sistema (vista previa completa de HTML).
fn open_in_browser(body: &str) -> Result<(), String> {
    let path = std::env::temp_dir().join("banconautas-vista-previa.html");
    std::fs::write(&path, body).map_err(|e| e.to_string())?;
    std::process::Command::new("explorer").arg(&path).spawn().map(|_| ()).map_err(|e| e.to_string())
}

impl BanconautasApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let path = default_data_path();
        let history_path = path.with_file_name("historial.json");
        let dark = std::fs::read_to_string(path.with_file_name("ajustes.json"))
            .ok()
            .and_then(|t| serde_json::from_str::<Settings>(&t).ok())
            .map_or(true, |s| s.dark);
        apply_theme(&cc.egui_ctx, dark);

        let (store, status) = match Store::load(&path) {
            Ok(store) => (store, String::new()),
            Err(e) => {
                // No sobrescribimos un archivo dañado: se aparta con otro nombre.
                let backup = path.with_extension("json.corrupto");
                let _ = std::fs::rename(&path, &backup);
                (Store::default(), format!("No se pudo leer el archivo de datos ({e}). Se guardó una copia en {}", backup.display()))
            }
        };

        Self {
            store,
            path,
            history: History::load(&history_path),
            history_path,
            opened: None,
            draft: None,
            dirty: false,
            filter: String::new(),
            side_tab: SideTab::Collections,
            tab: Tab::Params,
            dialog: None,
            status,
            shown: None,
            pending: None,
            resp_tab: RespTab::Body,
            view_mode: ViewMode::Pretty,
            body_format: BodyFormat::Auto,
            body_view: None,
            tree_force: None,
            dark,
        }
    }

    fn toggle_theme(&mut self, ctx: &egui::Context) {
        self.dark = !self.dark;
        apply_theme(ctx, self.dark);
        let json = serde_json::to_string(&Settings { dark: self.dark }).unwrap_or_default();
        let _ = std::fs::write(self.path.with_file_name("ajustes.json"), json);
    }

    fn selected(&self) -> Option<(u64, u64)> {
        match self.opened {
            Some(Opened::Saved(c, r)) => Some((c, r)),
            _ => None,
        }
    }

    fn persist(&mut self) {
        if let Err(e) = self.store.save(&self.path) {
            self.status = format!("Error al guardar: {e}");
        }
    }

    fn persist_history(&mut self) {
        if let Err(e) = self.history.save(&self.history_path) {
            self.status = format!("Error al guardar el historial: {e}");
        }
    }

    // ---------- Envío HTTP ----------

    /// Colección de la que viene lo abierto (para sus variables y su auth).
    fn source_of(&self, origin: Opened) -> Option<(u64, u64)> {
        match origin {
            Opened::Saved(c, r) => Some((c, r)),
            Opened::History(h) => self.history.get(h).and_then(|e| e.source),
        }
    }

    /// Request listo para enviar: variables sustituidas y auth aplicada.
    fn prepared(&self, req: &Request, col: Option<u64>) -> Prepared {
        let collection = col.and_then(|c| self.store.collection(c));
        let auth = prepare::effective_auth(req, collection);
        prepare::prepare(req, auth, &Vars::for_store(&self.store, col))
    }

    fn start_send(&mut self, ctx: &egui::Context) {
        let (Some(origin), Some(draft)) = (self.opened, self.draft.as_ref()) else { return };
        let request = draft.cleaned();
        let source = self.source_of(origin);
        let prepared = self.prepared(&request, source.map(|(c, _)| c));
        self.status = if prepared.missing.is_empty() {
            String::new()
        } else {
            format!("⚠ Variables sin definir (se envían tal cual): {}", prepared.missing.iter().map(|m| format!("{{{{{m}}}}}")).collect::<Vec<_>>().join(", "))
        };
        let ctx = ctx.clone();
        let rx = http::send_async(prepared, move || ctx.request_repaint());
        self.pending = Some(Pending { origin, source, request, rx, started: Instant::now() });
    }

    fn open_code_dialog(&mut self) {
        let (Some(origin), Some(draft)) = (self.opened, self.draft.as_ref()) else { return };
        let request = draft.cleaned();
        let prepared = self.prepared(&request, self.source_of(origin).map(|(c, _)| c));
        let lang = codegen::Lang::Curl;
        let code = codegen::generate(lang, &prepared);
        self.dialog = Some(Dialog::Code(CodeState { prepared, lang, code }));
    }

    fn import_postman_file(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .set_title("Importar colección o entorno de Postman")
            .add_filter("Postman (JSON)", &["json"])
            .pick_file()
        else {
            return;
        };
        let result = std::fs::read_to_string(&path)
            .map_err(|e| format!("No se pudo leer el archivo: {e}"))
            .and_then(|text| postman::import(&text, &mut || self.store.new_id()));
        match result {
            Ok(postman::Imported::Collection(c)) => {
                self.status = format!("Importada la colección «{}» ({} requests)", c.name, c.requests.len());
                self.store.collections.push(c);
                self.side_tab = SideTab::Collections;
            }
            Ok(postman::Imported::Environment(e)) => {
                self.status = format!("Importado el entorno «{}» ({} variables). Actívalo arriba a la derecha.", e.name, e.values.len());
                self.store.environments.push(e);
            }
            Err(e) => {
                self.status = e;
                return;
            }
        }
        self.persist();
    }

    fn export_collection(&mut self, id: u64) {
        let Some(col) = self.store.collection(id) else { return };
        let Some(path) = rfd::FileDialog::new()
            .set_title("Exportar colección (formato Postman v2.1)")
            .set_file_name(format!("{}.postman_collection.json", safe_file_name(&col.name)))
            .add_filter("Postman (JSON)", &["json"])
            .save_file()
        else {
            return;
        };
        self.status = match std::fs::write(&path, postman::export_collection(col)) {
            Ok(()) => format!("Colección exportada a {}", path.display()),
            Err(e) => format!("No se pudo exportar: {e}"),
        };
    }

    fn env_dialog(&self) -> Dialog {
        Dialog::Environments(EnvState {
            envs: self.store.environments.clone(),
            globals: self.store.globals.clone(),
            sel: self.store.active_env.or_else(|| self.store.environments.first().map(|e| e.id)),
        })
    }

    fn poll_response(&mut self) {
        let Some(p) = &self.pending else { return };
        match p.rx.try_recv() {
            Ok(result) => {
                let p = self.pending.take().unwrap();
                let id = self.history.push(p.source, p.request, result);
                if self.opened == Some(p.origin) {
                    self.shown = Some(id);
                }
                self.persist_history();
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => self.pending = None,
        }
    }

    // ---------- Panel de respuesta ----------

    fn response_view(&mut self, ui: &mut egui::Ui) {
        let sending = self.pending.as_ref().filter(|p| Some(p.origin) == self.opened).map(|p| p.started);
        let mut cancel = false;
        let entry = self.shown.and_then(|id| self.history.get(id)).cloned();

        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.strong("Respuesta");
            ui.add_space(12.0);
            if let Some(started) = sending {
                ui.spinner();
                ui.weak(format!("Enviando… {:.1} s", started.elapsed().as_secs_f32()));
                if ui.button("Cancelar").clicked() {
                    cancel = true;
                }
                ui.ctx().request_repaint_after(Duration::from_millis(100));
            } else if let Some(e) = &entry {
                if let Some(r) = &e.response {
                    ui.label(RichText::new(format!("{} {}", r.status, r.reason)).strong().color(status_color(ui.visuals().dark_mode, r.status)));
                    ui.separator();
                    ui.weak(format!("{} ms", r.elapsed_ms));
                    ui.separator();
                    ui.weak(http::format_size(r.size));
                    ui.separator();
                }
                ui.weak(format!("{} {}", history::day_label(e.timestamp), history::time_label(e.timestamp)));
            }
        });
        if cancel {
            self.pending = None; // el hilo termina solo; su resultado se descarta
        }
        ui.separator();

        if sending.is_some() {
            return;
        }
        let Some(entry) = entry else {
            ui.add_space(20.0);
            ui.vertical_centered(|ui| ui.weak("Pulsa Enviar (Ctrl+Enter) para ver aquí la respuesta."));
            return;
        };
        let Some(resp) = entry.response else {
            ui.add_space(10.0);
            ui.colored_label(ERROR_RED, RichText::new(entry.error.unwrap_or_default()).size(15.0));
            return;
        };

        // Pestañas Body / Headers
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.resp_tab, RespTab::Body, "Body");
            ui.selectable_value(&mut self.resp_tab, RespTab::Headers, format!("Headers ({})", resp.headers.len()));
            let cookies = parse_cookies(&resp.headers);
            ui.selectable_value(&mut self.resp_tab, RespTab::Cookies, format!("Cookies ({})", cookies.len()));
        });

        if self.resp_tab == RespTab::Cookies {
            let cookies = parse_cookies(&resp.headers);
            if cookies.is_empty() {
                ui.add_space(10.0);
                ui.weak("La respuesta no trae cookies (cabecera Set-Cookie).");
                return;
            }
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                egui::Grid::new("resp-cookies").num_columns(3).striped(true).spacing([16.0, 4.0]).show(ui, |ui| {
                    ui.strong("Nombre");
                    ui.strong("Valor");
                    ui.strong("Atributos");
                    ui.end_row();
                    for (name, value, attrs) in &cookies {
                        ui.strong(name);
                        ui.add(egui::Label::new(value.as_str()).selectable(true));
                        ui.weak(attrs);
                        ui.end_row();
                    }
                });
            });
            return;
        }

        if self.resp_tab == RespTab::Headers {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                egui::Grid::new("resp-headers").num_columns(2).striped(true).spacing([16.0, 4.0]).show(ui, |ui| {
                    for (k, v) in &resp.headers {
                        ui.strong(k);
                        ui.add(egui::Label::new(v.as_str()).selectable(true));
                        ui.end_row();
                    }
                });
            });
            return;
        }

        // Barra: Pretty | Raw | Preview  ·  formato  ·  copiar
        let detected = format::detect(resp.header("content-type"), &resp.body);
        let effective = if self.body_format == BodyFormat::Auto { detected } else { self.body_format };
        let mut copy = false;
        let mut browser = false;
        let mut save_file = false;
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.view_mode, ViewMode::Pretty, "Pretty");
            ui.selectable_value(&mut self.view_mode, ViewMode::Raw, "Raw");
            ui.selectable_value(&mut self.view_mode, ViewMode::Preview, "Preview");
            ui.separator();
            let label = |f: BodyFormat| {
                if f == BodyFormat::Auto { format!("Auto ({})", detected.label()) } else { f.label().to_string() }
            };
            egui::ComboBox::from_id_salt("body-format")
                .width(110.0)
                .selected_text(label(self.body_format))
                .show_ui(ui, |ui| {
                    for f in BodyFormat::ALL {
                        ui.selectable_value(&mut self.body_format, f, label(f));
                    }
                })
                .response
                .on_hover_text("Formato con el que se interpreta el body");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("💾 Guardar").on_hover_text("Guardar la respuesta en un archivo").clicked() {
                    save_file = true;
                }
                if ui.button("📋 Copiar").clicked() {
                    copy = true;
                }
                if effective == BodyFormat::Html && ui.button("🌐 Abrir en el navegador").clicked() {
                    browser = true;
                }
                if effective == BodyFormat::Json && self.view_mode == ViewMode::Preview {
                    if ui.button("⊟ Contraer todo").clicked() {
                        self.tree_force = Some(false);
                    }
                    if ui.button("⊞ Expandir todo").clicked() {
                        self.tree_force = Some(true);
                    }
                }
            });
        });

        if resp.truncated {
            ui.colored_label(
                Color32::from_rgb(255, 170, 80),
                format!(
                    "⚠ Body recortado: el historial guarda solo los primeros {} (tamaño real {}). Vuelve a enviar para verlo completo.",
                    http::format_size(crate::history::MAX_STORED_BODY),
                    http::format_size(resp.size)
                ),
            );
        }

        // Calcula (o reutiliza) la vista del body
        let dark = ui.visuals().dark_mode;
        let key = (entry.id, effective, self.view_mode, dark);
        if self.body_view.as_ref().is_none_or(|v| v.key != key) {
            let font = TextStyle::Monospace.resolve(ui.style());
            self.body_view = Some(build_body_view(entry.id, &resp, effective, self.view_mode, font, dark));
        }
        let force = self.tree_force.take();
        let view = self.body_view.as_ref().unwrap();

        if copy {
            ui.ctx().copy_text(view.text.clone());
            self.status = "Copiado al portapapeles".into();
        }
        if save_file {
            let ext = match effective {
                BodyFormat::Json => "json",
                BodyFormat::Xml => "xml",
                BodyFormat::Html => "html",
                _ => "txt",
            };
            if let Some(path) = rfd::FileDialog::new().set_title("Guardar respuesta").set_file_name(format!("respuesta.{ext}")).save_file() {
                self.status = match std::fs::write(&path, &resp.body) {
                    Ok(()) => format!("Respuesta guardada en {}", path.display()),
                    Err(e) => format!("No se pudo guardar: {e}"),
                };
            }
        }
        if browser {
            self.status = match open_in_browser(&resp.body) {
                Ok(()) => "Abriendo la vista previa en el navegador…".into(),
                Err(e) => format!("No se pudo abrir el navegador: {e}"),
            };
        }
        if let Some(w) = &view.warning {
            let ct = resp.header("content-type").unwrap_or("desconocido");
            let hint = if detected != effective {
                format!(" El servidor respondió con Content-Type «{ct}» (se detecta como {}).", detected.label())
            } else {
                String::new()
            };
            ui.colored_label(
                if dark { Color32::from_rgb(255, 170, 80) } else { Color32::from_rgb(190, 100, 0) },
                format!("⚠ {w}.{hint} Se muestra el body sin formato."),
            );
        }
        if resp.body.is_empty() {
            ui.add_space(10.0);
            ui.weak("La respuesta no tiene body.");
            return;
        }

        let read_only_text = |ui: &mut egui::Ui, text: &str, wrap: bool| {
            let mut t = text;
            let edit = TextEdit::multiline(&mut t).code_editor().desired_width(f32::INFINITY);
            if wrap {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| ui.add(edit));
            } else {
                egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| ui.add(edit));
            }
        };

        match (self.view_mode, effective) {
            (ViewMode::Raw, _) => read_only_text(ui, &view.text, true),
            (ViewMode::Preview, BodyFormat::Json) if view.json.is_some() => code_block(ui, |ui| {
                egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
                    viewer::json_tree(ui, view.json.as_ref().unwrap(), force);
                });
            }),
            (ViewMode::Preview, BodyFormat::Html) => {
                ui.weak("Vista simplificada (solo texto). Usa «Abrir en el navegador» para verla completa.");
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    if let Some(h) = &view.html {
                        viewer::html(ui, h);
                    }
                });
            }
            (ViewMode::Preview, BodyFormat::Text) => {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    ui.add(egui::Label::new(view.text.as_str()).selectable(true).wrap_mode(TextWrapMode::Wrap));
                });
            }
            _ => match &view.job {
                Some(job) => code_block(ui, |ui| {
                    let gutter = format::palette(dark).gutter;
                    egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = 12.0;
                            ui.add(
                                egui::Label::new(RichText::new(&view.line_numbers).monospace().color(gutter))
                                    .selectable(false)
                                    .wrap_mode(TextWrapMode::Extend),
                            );
                            ui.add(egui::Label::new(job.clone()).selectable(true).wrap_mode(TextWrapMode::Extend));
                        });
                    });
                }),
                None => read_only_text(ui, &view.text, false),
            },
        }
    }

    // ---------- Acciones ----------

    fn open(&mut self, target: Opened, force: bool) {
        if self.dirty && !force && self.opened != Some(target) {
            self.dialog = Some(Dialog::Confirm {
                message: "Hay cambios sin guardar. ¿Descartarlos?".into(),
                action: ConfirmAction::Discard(target),
            });
            return;
        }
        let (request, shown) = match target {
            Opened::Saved(c, r) => match self.store.request(c, r) {
                Some(req) => (req.clone(), self.history.latest_for((c, r))),
                None => return,
            },
            Opened::History(h) => match self.history.get(h) {
                Some(e) => (e.request.clone(), Some(h)),
                None => return,
            },
        };
        let mut draft = request;
        ensure_trailing(&mut draft.params);
        ensure_trailing(&mut draft.headers);
        ensure_trailing(&mut draft.urlencoded);
        self.opened = Some(target);
        self.draft = Some(draft);
        self.shown = shown;
        self.dirty = false;
    }

    fn close_editor(&mut self) {
        self.opened = None;
        self.draft = None;
        self.shown = None;
        self.dirty = false;
    }

    fn save(&mut self) {
        let Some(draft) = self.draft.as_ref() else { return };
        match self.opened {
            Some(Opened::Saved(col, req)) => {
                let clean = draft.cleaned();
                if let Some(stored) = self.store.request_mut(col, req) {
                    *stored = clean;
                }
                self.dirty = false;
                self.persist();
                self.status = "Guardado ✔".into();
            }
            Some(Opened::History(_)) => {
                let request = draft.cleaned();
                self.dialog = Some(self.save_as_dialog(request, true));
            }
            None => {}
        }
    }

    fn default_target(&self) -> Target {
        self.selected()
            .map(|(c, _)| c)
            .or_else(|| self.store.collections.first().map(|c| c.id))
            .map_or(Target::New, Target::Existing)
    }

    fn save_as_dialog(&self, request: Request, open_after: bool) -> Dialog {
        let name = if request.name.trim().is_empty() { suggest_name(&request.method, &request.url) } else { request.name.clone() };
        Dialog::SaveAs(SaveAsState { request, target: self.default_target(), new_collection: "Mi colección".into(), name, open_after })
    }

    fn new_import_dialog(&self) -> Dialog {
        Dialog::ImportCurl(ImportState {
            text: String::new(),
            target: self.default_target(),
            new_collection: "Importados".into(),
            name: String::new(),
        })
    }

    /// Devuelve la colección elegida, creándola si es nueva.
    fn resolve_target(&mut self, target: Target, new_name: &str) -> u64 {
        match target {
            Target::Existing(id) => id,
            Target::New => {
                let id = self.store.new_id();
                self.store.collections.push(Collection::new(id, new_name.trim()));
                id
            }
        }
    }

    fn apply(&mut self, action: Action) {
        match action {
            Action::Open(target) => self.open(target, false),
            Action::Show(d) => self.dialog = Some(d),
            Action::EditCollection(c) => {
                if let Some(col) = self.store.collection(c) {
                    let mut variables = col.variables.clone();
                    ensure_trailing(&mut variables);
                    self.dialog = Some(Dialog::CollectionSettings(ColState {
                        id: c,
                        name: col.name.clone(),
                        variables,
                        auth: col.auth.clone(),
                        auth_tab: false,
                    }));
                }
            }
            Action::ExportCollection(c) => self.export_collection(c),
            Action::Duplicate(c, r) => {
                let id = self.store.new_id();
                if let Some(col) = self.store.collection_mut(c) {
                    if let Some(pos) = col.requests.iter().position(|x| x.id == r) {
                        let mut copy = col.requests[pos].clone();
                        copy.id = id;
                        copy.name.push_str(" (copia)");
                        col.requests.insert(pos + 1, copy);
                    }
                }
                self.persist();
            }
            Action::SaveHistory(h) => {
                if let Some(e) = self.history.get(h) {
                    let request = e.request.clone();
                    let open_after = self.opened == Some(Opened::History(h)) && !self.dirty;
                    self.dialog = Some(self.save_as_dialog(request, open_after));
                }
            }
            Action::DeleteHistory(h) => {
                self.history.remove(h);
                if self.opened == Some(Opened::History(h)) {
                    self.close_editor();
                } else if self.shown == Some(h) {
                    self.shown = None;
                }
                self.persist_history();
            }
        }
    }

    fn apply_name(&mut self, action: NameAction, name: String) {
        match action {
            NameAction::NewCollection => {
                let id = self.store.new_id();
                self.store.collections.push(Collection::new(id, name));
            }
            NameAction::RenameCollection(c) => {
                if let Some(col) = self.store.collection_mut(c) {
                    col.name = name;
                }
            }
            NameAction::NewRequest(c) => {
                let id = self.store.new_id();
                if let Some(col) = self.store.collection_mut(c) {
                    col.requests.push(Request::new(id, name));
                    self.persist();
                    self.side_tab = SideTab::Collections;
                    self.open(Opened::Saved(c, id), false);
                }
                return;
            }
            NameAction::RenameRequest(c, r) => {
                if let Some(req) = self.store.request_mut(c, r) {
                    req.name = name.clone();
                }
                if self.selected() == Some((c, r)) {
                    if let Some(d) = self.draft.as_mut() {
                        d.name = name;
                    }
                }
            }
        }
        self.persist();
    }

    fn apply_confirm(&mut self, action: ConfirmAction) {
        match action {
            ConfirmAction::DeleteCollection(c) => {
                self.store.collections.retain(|x| x.id != c);
                if self.selected().is_some_and(|(sc, _)| sc == c) {
                    self.close_editor();
                }
                self.persist();
            }
            ConfirmAction::DeleteRequest(c, r) => {
                if let Some(col) = self.store.collection_mut(c) {
                    col.requests.retain(|x| x.id != r);
                }
                if self.selected() == Some((c, r)) {
                    self.close_editor();
                }
                self.persist();
            }
            ConfirmAction::Discard(target) => self.open(target, true),
            ConfirmAction::ClearHistory => {
                self.history.entries.clear();
                if matches!(self.opened, Some(Opened::History(_))) {
                    self.close_editor();
                }
                self.shown = None;
                self.persist_history();
                self.status = "Historial vaciado".into();
            }
        }
    }

    fn import_curl(&mut self, st: ImportState) {
        let Ok(parsed) = curl::parse(&st.text) else { return };
        let col_id = self.resolve_target(st.target, &st.new_collection);
        let name = if st.name.trim().is_empty() { suggest_name(&parsed.method, &parsed.url) } else { st.name.trim().to_string() };
        let req_id = self.store.new_id();
        let request = Request::from_curl(req_id, name.clone(), &parsed);
        if let Some(col) = self.store.collection_mut(col_id) {
            col.requests.push(request);
        }
        self.persist();
        self.status = format!("Importado «{name}»");
        self.side_tab = SideTab::Collections;
        self.open(Opened::Saved(col_id, req_id), false);
    }

    fn save_as(&mut self, st: SaveAsState) {
        let col_id = self.resolve_target(st.target, &st.new_collection);
        let req_id = self.store.new_id();
        let mut request = st.request;
        request.id = req_id;
        request.name = st.name.trim().to_string();
        let name = request.name.clone();
        if let Some(col) = self.store.collection_mut(col_id) {
            col.requests.push(request);
        }
        self.persist();
        self.status = format!("Guardado «{name}» en la colección");
        if st.open_after {
            let shown = self.shown;
            self.dirty = false;
            self.open(Opened::Saved(col_id, req_id), true);
            // Mantiene visible la respuesta que se estaba viendo.
            self.shown = shown.or(self.shown);
        }
    }

    // ---------- Barra lateral ----------

    fn sidebar(&mut self, ui: &mut egui::Ui) {
        let mut actions: Vec<Action> = vec![];

        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.side_tab, SideTab::Collections, RichText::new("📁 Colecciones").strong());
            ui.selectable_value(
                &mut self.side_tab,
                SideTab::History,
                RichText::new(format!("🕘 Historial ({})", self.history.entries.len())).strong(),
            );
        });
        ui.add_space(4.0);
        ui.add(TextEdit::singleline(&mut self.filter).hint_text("🔍 Buscar…").desired_width(f32::INFINITY));
        ui.separator();

        match self.side_tab {
            SideTab::Collections => self.collections_list(ui, &mut actions),
            SideTab::History => self.history_list(ui, &mut actions),
        }

        for a in actions {
            self.apply(a);
        }
    }

    fn collections_list(&self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        ui.horizontal(|ui| {
            ui.weak("Clic derecho para más opciones");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("➕ Nueva").on_hover_text("Nueva colección").clicked() {
                    actions.push(Action::Show(Dialog::Name {
                        title: "Nueva colección".into(),
                        value: "Nueva colección".into(),
                        action: NameAction::NewCollection,
                    }));
                }
            });
        });

        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            if self.store.collections.is_empty() {
                ui.add_space(20.0);
                ui.vertical_centered(|ui| ui.weak("Aún no tienes colecciones."));
            }
            let filter = self.filter.to_lowercase();

            for col in &self.store.collections {
                let col_match = col.name.to_lowercase().contains(&filter);
                let reqs: Vec<&Request> = col
                    .requests
                    .iter()
                    .filter(|r| col_match || r.name.to_lowercase().contains(&filter) || r.url.to_lowercase().contains(&filter))
                    .collect();
                if !filter.is_empty() && !col_match && reqs.is_empty() {
                    continue;
                }

                let header = egui::CollapsingHeader::new(RichText::new(format!("📁 {}", col.name)).strong())
                    .id_salt(("col", col.id))
                    .default_open(true)
                    .open(if filter.is_empty() { None } else { Some(true) });

                let resp = header.show(ui, |ui| {
                    for req in reqs {
                        let selected = self.selected() == Some((col.id, req.id));
                        ui.horizontal(|ui| {
                            method_label(ui, &req.method);
                            let r = ui.selectable_label(selected, &req.name);
                            let r = if req.url.is_empty() { r } else { r.on_hover_text(&req.url) };
                            if r.clicked() {
                                actions.push(Action::Open(Opened::Saved(col.id, req.id)));
                            }
                            r.context_menu(|ui| {
                                if ui.button("✏ Renombrar").clicked() {
                                    actions.push(Action::Show(Dialog::Name {
                                        title: "Renombrar request".into(),
                                        value: req.name.clone(),
                                        action: NameAction::RenameRequest(col.id, req.id),
                                    }));
                                    ui.close();
                                }
                                if ui.button("⧉ Duplicar").clicked() {
                                    actions.push(Action::Duplicate(col.id, req.id));
                                    ui.close();
                                }
                                if ui.button("🗑 Eliminar").clicked() {
                                    actions.push(Action::Show(Dialog::Confirm {
                                        message: format!("¿Eliminar el request «{}»?", req.name),
                                        action: ConfirmAction::DeleteRequest(col.id, req.id),
                                    }));
                                    ui.close();
                                }
                            });
                        });
                    }
                    if col.requests.is_empty() {
                        ui.weak("Colección vacía.");
                    }
                    if ui.small_button("➕ Añadir request").clicked() {
                        actions.push(Action::Show(Dialog::Name {
                            title: "Nuevo request".into(),
                            value: "Nuevo request".into(),
                            action: NameAction::NewRequest(col.id),
                        }));
                    }
                });

                resp.header_response.context_menu(|ui| {
                    if ui.button("➕ Añadir request").clicked() {
                        actions.push(Action::Show(Dialog::Name {
                            title: "Nuevo request".into(),
                            value: "Nuevo request".into(),
                            action: NameAction::NewRequest(col.id),
                        }));
                        ui.close();
                    }
                    if ui.button("⚙ Variables y autenticación").clicked() {
                        actions.push(Action::EditCollection(col.id));
                        ui.close();
                    }
                    if ui.button("⤒ Exportar (Postman v2.1)").clicked() {
                        actions.push(Action::ExportCollection(col.id));
                        ui.close();
                    }
                    if ui.button("✏ Renombrar").clicked() {
                        actions.push(Action::Show(Dialog::Name {
                            title: "Renombrar colección".into(),
                            value: col.name.clone(),
                            action: NameAction::RenameCollection(col.id),
                        }));
                        ui.close();
                    }
                    if ui.button("🗑 Eliminar").clicked() {
                        actions.push(Action::Show(Dialog::Confirm {
                            message: format!("¿Eliminar la colección «{}» y sus {} request(s)?", col.name, col.requests.len()),
                            action: ConfirmAction::DeleteCollection(col.id),
                        }));
                        ui.close();
                    }
                });
            }
        });
    }

    fn history_list(&self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        ui.horizontal(|ui| {
            ui.weak(format!("Últimos {} envíos", history::MAX_ENTRIES));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let clear = ui.add_enabled(!self.history.entries.is_empty(), egui::Button::new("🗑 Limpiar"));
                if clear.clicked() {
                    actions.push(Action::Show(Dialog::Confirm {
                        message: "¿Borrar todo el historial de solicitudes?".into(),
                        action: ConfirmAction::ClearHistory,
                    }));
                }
            });
        });

        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            if self.history.entries.is_empty() {
                ui.add_space(20.0);
                ui.vertical_centered(|ui| ui.weak("Aún no has enviado solicitudes."));
            }
            let filter = self.filter.to_lowercase();
            let mut last_day = String::new();

            for e in &self.history.entries {
                let req = &e.request;
                if !filter.is_empty()
                    && !req.url.to_lowercase().contains(&filter)
                    && !req.name.to_lowercase().contains(&filter)
                    && !req.method.to_lowercase().contains(&filter)
                {
                    continue;
                }
                let day = history::day_label(e.timestamp);
                if day != last_day {
                    ui.add_space(4.0);
                    ui.label(RichText::new(&day).small().strong().color(Color32::GRAY));
                    last_day = day;
                }

                ui.horizontal(|ui| {
                    method_label(ui, &req.method);
                    match &e.response {
                        Some(r) => ui.label(RichText::new(r.status.to_string()).small().strong().color(status_color(ui.visuals().dark_mode, r.status))),
                        None => ui.label(RichText::new("ERR").small().strong().color(ERROR_RED)),
                    };
                    let selected = self.opened == Some(Opened::History(e.id));
                    let tip = format!(
                        "{} {}\n{} {}{}",
                        req.method,
                        req.url,
                        history::day_label(e.timestamp),
                        history::time_label(e.timestamp),
                        match (&e.response, &e.error) {
                            (Some(r), _) => format!(" · {} ms · {}", r.elapsed_ms, http::format_size(r.size)),
                            (None, Some(err)) => format!("\n{err}"),
                            _ => String::new(),
                        }
                    );
                    let r = ui.selectable_label(selected, short_url(&req.url, 34)).on_hover_text(tip);
                    if r.clicked() {
                        actions.push(Action::Open(Opened::History(e.id)));
                    }
                    r.context_menu(|ui| {
                        if ui.button("💾 Guardar en colección").clicked() {
                            actions.push(Action::SaveHistory(e.id));
                            ui.close();
                        }
                        if ui.button("🗑 Eliminar del historial").clicked() {
                            actions.push(Action::DeleteHistory(e.id));
                            ui.close();
                        }
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.small(RichText::new(history::time_label(e.timestamp)).weak());
                    });
                });
            }
        });
    }

    // ---------- Editor ----------

    fn welcome(&mut self, ui: &mut egui::Ui) {
        ui.vertical_centered(|ui| {
            ui.add_space(ui.available_height() * 0.35);
            ui.heading(RichText::new("Bienvenido a Banconautas").size(28.0));
            ui.add_space(6.0);
            ui.weak("Crea una colección y añádele requests, o importa un comando cURL o una colección de Postman.");
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                ui.add_space((ui.available_width() - 470.0).max(0.0) / 2.0);
                if ui.add(egui::Button::new(RichText::new("Crear colección").color(Color32::WHITE)).fill(ACCENT)).clicked() {
                    self.dialog = Some(Dialog::Name {
                        title: "Nueva colección".into(),
                        value: "Nueva colección".into(),
                        action: NameAction::NewCollection,
                    });
                }
                if ui.button("⤓ Importar cURL").clicked() {
                    self.dialog = Some(self.new_import_dialog());
                }
                if ui.button("⤓ Importar de Postman").clicked() {
                    self.import_postman_file();
                }
            });
        });
    }

    fn editor(&mut self, ui: &mut egui::Ui) {
        let Some(opened) = self.opened else { return };
        let location = match opened {
            Opened::Saved(c, _) => self.store.collection(c).map(|c| c.name.clone()).unwrap_or_default(),
            Opened::History(h) => match self.history.get(h) {
                Some(e) => format!("🕘 Historial · {} {}", history::day_label(e.timestamp), history::time_label(e.timestamp)),
                None => "🕘 Historial".into(),
            },
        };
        let from_history = matches!(opened, Opened::History(_));
        let sending = self.pending.as_ref().is_some_and(|p| p.origin == opened);
        let col = self.source_of(opened).map(|(c, _)| c);
        let inherited = col.and_then(|c| self.store.collection(c)).map(|c| c.auth.clone());
        let resolved = self.draft.as_ref().map(|d| self.prepared(&d.cleaned(), col));
        let Some(draft) = self.draft.as_mut() else { return };
        let mut changed = false;
        let mut save = false;
        let mut send = false;
        let mut code = false;

        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.weak(&location);
            ui.weak("/");
            changed |= ui
                .add(TextEdit::singleline(&mut draft.name).font(TextStyle::Heading).desired_width(300.0))
                .changed();
            if self.dirty {
                ui.colored_label(ACCENT, "●").on_hover_text("Cambios sin guardar");
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let label = if from_history { "💾 Guardar en colección" } else { "💾 Guardar  (Ctrl+S)" };
                if ui.button(label).clicked() {
                    save = true;
                }
                if ui.button("</> Código").on_hover_text("Generar código: cURL, Python, JavaScript, PowerShell").clicked() {
                    code = true;
                }
            });
        });
        ui.add_space(6.0);

        // Método + URL
        ui.horizontal(|ui| {
            let current = draft.method.clone();
            egui::ComboBox::from_id_salt("method")
                .width(90.0)
                .selected_text(RichText::new(&current).strong().color(method_color(ui.visuals().dark_mode, &current)))
                .show_ui(ui, |ui| {
                    for m in METHODS {
                        let label = RichText::new(m).strong().color(method_color(ui.visuals().dark_mode, m));
                        changed |= ui.selectable_value(&mut draft.method, m.to_string(), label).changed();
                    }
                });
            let width = (ui.available_width() - 80.0).max(100.0);
            let url = ui.add(
                TextEdit::singleline(&mut draft.url)
                    .font(TextStyle::Monospace)
                    .hint_text("https://api.ejemplo.com/recurso  ·  usa {{variables}}")
                    .desired_width(width),
            );
            let url = match &resolved {
                Some(p) if draft.url.contains("{{") => {
                    let mut tip = format!("Se enviará a:\n{}", p.url);
                    if !p.missing.is_empty() {
                        tip.push_str(&format!("\n\n⚠ Sin definir: {}", p.missing.join(", ")));
                    }
                    url.on_hover_text(tip)
                }
                _ => url,
            };
            if url.changed() {
                let disabled: Vec<KeyValue> =
                    draft.params.iter().filter(|p| !p.enabled && !p.is_empty()).cloned().collect();
                draft.params = params_from_url(&draft.url);
                draft.params.extend(disabled);
                ensure_trailing(&mut draft.params);
                changed = true;
            }
            let send_btn = egui::Button::new(RichText::new("Enviar").strong().color(Color32::WHITE)).fill(ACCENT);
            if ui.add_enabled(!sending, send_btn).on_hover_text("Ctrl+Enter").clicked() {
                send = true;
            }
        });
        ui.add_space(8.0);

        // Pestañas
        let count = |rows: &[KeyValue]| rows.iter().filter(|r| r.enabled && !r.key.is_empty()).count();
        let label = |name: &str, n: usize| if n > 0 { format!("{name} ({n})") } else { name.to_string() };
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.tab, Tab::Params, label("Params", count(&draft.params)));
            let auth_label = match &draft.auth {
                Auth::Inherit | Auth::None => "Auth".to_string(),
                a => format!("Auth ({})", a.label()),
            };
            ui.selectable_value(&mut self.tab, Tab::Auth, auth_label);
            ui.selectable_value(&mut self.tab, Tab::Headers, label("Headers", count(&draft.headers)));
            let body_label = match draft.body_mode {
                BodyMode::None => "Body".to_string(),
                BodyMode::Raw if draft.body.is_empty() => "Body".to_string(),
                BodyMode::Raw => format!("Body ({})", draft.raw_type.label()),
                m => format!("Body ({})", m.label()),
            };
            ui.selectable_value(&mut self.tab, Tab::Body, body_label);
        });
        ui.separator();

        match self.tab {
            Tab::Params => {
                if kv_table(ui, "params", &mut draft.params) {
                    draft.url = url_with_params(&draft.url, &draft.params);
                    changed = true;
                }
            }
            Tab::Auth => {
                ui.add_space(4.0);
                changed |= auth_editor(ui, "request", &mut draft.auth, col.is_some(), inherited.as_ref());
            }
            Tab::Headers => {
                changed |= kv_table(ui, "headers", &mut draft.headers);
                if let Some(p) = &resolved {
                    let auto: Vec<&(String, String)> = p
                        .headers
                        .iter()
                        .filter(|(k, _)| !draft.headers.iter().any(|h| h.enabled && h.key.trim().eq_ignore_ascii_case(k)))
                        .collect();
                    if !auto.is_empty() {
                        ui.add_space(6.0);
                        ui.weak("Se añaden automáticamente:");
                        for (k, v) in auto {
                            let v = if k.eq_ignore_ascii_case("authorization") { "••••••".to_string() } else { v.clone() };
                            ui.weak(format!("   {k}: {v}"));
                        }
                    }
                }
            }
            Tab::Body => {
                ui.horizontal(|ui| {
                    for m in BodyMode::ALL {
                        changed |= ui.radio_value(&mut draft.body_mode, m, m.label()).changed();
                    }
                    if draft.body_mode == BodyMode::Raw {
                        ui.separator();
                        egui::ComboBox::from_id_salt("raw-type").width(100.0).selected_text(draft.raw_type.label()).show_ui(ui, |ui| {
                            for t in RawType::ALL {
                                changed |= ui.selectable_value(&mut draft.raw_type, t, t.label()).changed();
                            }
                        });
                        if ui.button("{ } Formatear JSON").clicked() {
                            match serde_json::from_str::<serde_json::Value>(&draft.body) {
                                Ok(v) => {
                                    draft.body = serde_json::to_string_pretty(&v).unwrap_or_default();
                                    draft.raw_type = RawType::Json;
                                    changed = true;
                                }
                                Err(e) => self.status = format!("El body no es JSON válido: {e}"),
                            }
                        }
                    }
                });
                if matches!(draft.method.as_str(), "GET" | "HEAD") && draft.body_mode != BodyMode::None {
                    ui.weak("Nota: los requests GET y HEAD se envían sin body.");
                }
                ui.add_space(4.0);
                match draft.body_mode {
                    BodyMode::None => {
                        ui.weak("Este request no tiene body.");
                    }
                    BodyMode::Raw => {
                        egui::ScrollArea::vertical().show(ui, |ui| {
                            changed |= ui
                                .add(
                                    TextEdit::multiline(&mut draft.body)
                                        .code_editor()
                                        .hint_text("{ \"clave\": \"valor\" }")
                                        .desired_rows(18)
                                        .desired_width(f32::INFINITY),
                                )
                                .changed();
                        });
                    }
                    BodyMode::UrlEncoded => changed |= kv_table(ui, "urlencoded", &mut draft.urlencoded),
                    BodyMode::FormData => changed |= form_table(ui, &mut draft.form),
                }
            }
        }

        if changed {
            self.dirty = true;
        }
        if code {
            self.open_code_dialog();
        }
        if save {
            self.save();
        }
        if send {
            self.start_send(ui.ctx());
        }
    }

    // ---------- Diálogos ----------

    /// Selector de colección destino (existente o nueva), usado al importar y al guardar.
    fn target_picker(store: &Store, ui: &mut egui::Ui, id: &str, target: &mut Target, new_collection: &mut String) {
        ui.label("Colección:");
        let current = match *target {
            Target::Existing(id) => store.collection(id).map(|c| c.name.clone()).unwrap_or_default(),
            Target::New => "➕ Nueva colección".into(),
        };
        egui::ComboBox::from_id_salt(id).width(300.0).selected_text(current).show_ui(ui, |ui| {
            for c in &store.collections {
                ui.selectable_value(target, Target::Existing(c.id), &c.name);
            }
            ui.selectable_value(target, Target::New, "➕ Nueva colección");
        });
        ui.end_row();
        if *target == Target::New {
            ui.label("Nombre colección:");
            ui.add(TextEdit::singleline(new_collection).desired_width(300.0));
            ui.end_row();
        }
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.dialog.take() else { return };
        let mut accepted = false;
        let mut closed = false;

        let primary = |text: &str| egui::Button::new(RichText::new(text).color(Color32::WHITE)).fill(ACCENT);

        let modal = egui::Modal::new(egui::Id::unique("banconautas-dialog")).show(ctx, |ui| match &mut dialog {
            Dialog::Name { title, value, .. } => {
                ui.set_width(340.0);
                ui.heading(title.as_str());
                ui.add_space(6.0);
                let r = ui.add(TextEdit::singleline(value).desired_width(f32::INFINITY));
                if !r.has_focus() && !r.lost_focus() && ui.memory(|m| m.focused().is_none()) {
                    r.request_focus();
                }
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let ok = ui.add_enabled(!value.trim().is_empty(), primary("Aceptar"));
                    if ok.clicked() || (enter && !value.trim().is_empty()) {
                        accepted = true;
                    }
                    if ui.button("Cancelar").clicked() {
                        closed = true;
                    }
                });
            }
            Dialog::Confirm { message, .. } => {
                ui.set_width(340.0);
                ui.label(message.as_str());
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.add(primary("Sí")).clicked() {
                        accepted = true;
                    }
                    if ui.button("Cancelar").clicked() {
                        closed = true;
                    }
                });
            }
            Dialog::SaveAs(st) => {
                ui.set_width(460.0);
                ui.heading("Guardar en colección");
                ui.horizontal(|ui| {
                    method_label(ui, &st.request.method);
                    ui.monospace(short_url(&st.request.url, 50));
                });
                ui.add_space(6.0);
                egui::Grid::new("saveas-grid").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                    Self::target_picker(&self.store, ui, "saveas-target", &mut st.target, &mut st.new_collection);
                    ui.label("Nombre request:");
                    ui.add(TextEdit::singleline(&mut st.name).desired_width(300.0));
                    ui.end_row();
                });
                ui.add_space(8.0);
                let ok = !st.name.trim().is_empty() && (st.target != Target::New || !st.new_collection.trim().is_empty());
                ui.horizontal(|ui| {
                    if ui.add_enabled(ok, primary("Guardar")).clicked() {
                        accepted = true;
                    }
                    if ui.button("Cancelar").clicked() {
                        closed = true;
                    }
                });
            }
            Dialog::Environments(st) => {
                ui.set_width(760.0);
                ui.heading("Entornos y variables");
                ui.weak("Usa {{nombre}} en la URL, headers, body o auth. Prioridad: entorno activo > colección > globales.");
                ui.add_space(6.0);
                let mut delete = None;
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(200.0);
                        ui.selectable_value(&mut st.sel, None, "🌐 Globales");
                        ui.separator();
                        for e in &st.envs {
                            let active = self.store.active_env == Some(e.id);
                            let text = if active { format!("✔ {}", e.name) } else { e.name.clone() };
                            ui.selectable_value(&mut st.sel, Some(e.id), text);
                        }
                        ui.add_space(6.0);
                        if ui.button("➕ Nuevo entorno").clicked() {
                            let id = self.store.new_id();
                            st.envs.push(Environment { id, name: format!("Entorno {}", st.envs.len() + 1), values: vec![] });
                            st.sel = Some(id);
                        }
                    });
                    ui.separator();
                    ui.vertical(|ui| {
                        ui.set_min_height(300.0);
                        match st.sel.and_then(|id| st.envs.iter_mut().find(|e| e.id == id)) {
                            Some(env) => {
                                ui.horizontal(|ui| {
                                    ui.label("Nombre:");
                                    ui.add(TextEdit::singleline(&mut env.name).desired_width(220.0));
                                    if ui.button("⤒ Exportar").on_hover_text("Exportar en formato Postman").clicked() {
                                        if let Some(path) = rfd::FileDialog::new()
                                            .set_file_name(format!("{}.postman_environment.json", safe_file_name(&env.name)))
                                            .add_filter("Postman (JSON)", &["json"])
                                            .save_file()
                                        {
                                            self.status = match std::fs::write(&path, postman::export_environment(env)) {
                                                Ok(()) => format!("Entorno exportado a {}", path.display()),
                                                Err(e) => format!("No se pudo exportar: {e}"),
                                            };
                                        }
                                    }
                                    if ui.button("🗑 Eliminar").clicked() {
                                        delete = Some(env.id);
                                    }
                                });
                                ui.add_space(4.0);
                                kv_table(ui, "env-values", &mut env.values);
                            }
                            None => {
                                ui.label("Variables globales: valen para todas las colecciones y entornos.");
                                ui.add_space(4.0);
                                kv_table(ui, "global-values", &mut st.globals);
                            }
                        }
                    });
                });
                if let Some(id) = delete {
                    st.envs.retain(|e| e.id != id);
                    st.sel = None;
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.add(primary("Guardar")).clicked() {
                        accepted = true;
                    }
                    if ui.button("Cancelar").clicked() {
                        closed = true;
                    }
                });
            }
            Dialog::CollectionSettings(st) => {
                ui.set_width(620.0);
                ui.heading(format!("Colección «{}»", st.name));
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut st.auth_tab, false, "Variables");
                    ui.selectable_value(&mut st.auth_tab, true, format!("Autenticación ({})", st.auth.label()));
                });
                ui.separator();
                ui.allocate_ui(egui::vec2(600.0, 260.0), |ui| {
                    ui.set_min_height(240.0);
                    if st.auth_tab {
                        ui.weak("La usan los requests de la colección que tengan «Heredar de la colección».");
                        ui.add_space(4.0);
                        auth_editor(ui, "collection", &mut st.auth, false, None);
                    } else {
                        ui.weak("Disponibles como {{nombre}} en todos los requests de esta colección.");
                        ui.add_space(4.0);
                        kv_table(ui, "col-vars", &mut st.variables);
                    }
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.add(primary("Guardar")).clicked() {
                        accepted = true;
                    }
                    if ui.button("Cancelar").clicked() {
                        closed = true;
                    }
                });
            }
            Dialog::Code(st) => {
                ui.set_width(720.0);
                ui.heading("Código del request");
                ui.horizontal(|ui| {
                    ui.label("Lenguaje:");
                    let before = st.lang;
                    egui::ComboBox::from_id_salt("code-lang").width(180.0).selected_text(st.lang.label()).show_ui(ui, |ui| {
                        for l in codegen::Lang::ALL {
                            ui.selectable_value(&mut st.lang, l, l.label());
                        }
                    });
                    if st.lang != before {
                        st.code = codegen::generate(st.lang, &st.prepared);
                    }
                });
                if !st.prepared.missing.is_empty() {
                    ui.colored_label(Color32::from_rgb(255, 170, 80), format!("⚠ Variables sin definir: {}", st.prepared.missing.join(", ")));
                }
                ui.weak("Las variables ya están sustituidas. Ojo: el código incluye tus tokens o contraseñas.");
                ui.add_space(4.0);
                egui::ScrollArea::both().max_height(380.0).show(ui, |ui| {
                    let mut text = st.code.as_str();
                    ui.add(TextEdit::multiline(&mut text).code_editor().desired_width(f32::INFINITY).desired_rows(14));
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.add(primary("📋 Copiar")).clicked() {
                        ui.ctx().copy_text(st.code.clone());
                        self.status = "Código copiado al portapapeles".into();
                        closed = true;
                    }
                    if ui.button("Cerrar").clicked() {
                        closed = true;
                    }
                });
            }
            Dialog::ImportCurl(st) => {
                ui.set_width(620.0);
                ui.heading("Importar cURL");
                ui.weak("Pega un comando cURL (formato bash, cmd de Windows o PowerShell).");
                ui.add_space(6.0);
                egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                    ui.add(
                        TextEdit::multiline(&mut st.text)
                            .code_editor()
                            .desired_rows(8)
                            .desired_width(f32::INFINITY)
                            .hint_text("curl -X POST https://api.ejemplo.com/users \\\n  -H 'Content-Type: application/json' \\\n  -d '{\"nombre\":\"Ana\"}'"),
                    );
                });
                ui.add_space(6.0);

                let parsed = if st.text.trim().is_empty() { None } else { Some(curl::parse(&st.text)) };
                match &parsed {
                    Some(Ok(p)) => {
                        egui::Frame::group(ui.style()).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(&p.method).strong().color(method_color(ui.visuals().dark_mode, &p.method)));
                                ui.monospace(&p.url);
                            });
                            ui.weak(format!(
                                "{} header(s) · body: {}",
                                p.headers.len(),
                                if p.body.is_empty() { "vacío".to_string() } else { format!("{} caracteres", p.body.chars().count()) }
                            ));
                            if !p.ignored.is_empty() {
                                ui.weak(format!("Opciones ignoradas: {}", p.ignored.join(", ")));
                            }
                        });
                    }
                    Some(Err(e)) => {
                        ui.colored_label(ERROR_RED, e);
                    }
                    None => {}
                }
                ui.add_space(6.0);

                let suggested = match &parsed {
                    Some(Ok(p)) => suggest_name(&p.method, &p.url),
                    _ => "Nombre del request".into(),
                };
                egui::Grid::new("import-grid").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                    Self::target_picker(&self.store, ui, "import-target", &mut st.target, &mut st.new_collection);
                    ui.label("Nombre request:");
                    ui.add(TextEdit::singleline(&mut st.name).hint_text(suggested).desired_width(300.0));
                    ui.end_row();
                });
                ui.add_space(8.0);

                let can_import =
                    matches!(parsed, Some(Ok(_))) && (st.target != Target::New || !st.new_collection.trim().is_empty());
                ui.horizontal(|ui| {
                    if ui.add_enabled(can_import, primary("Importar")).clicked() {
                        accepted = true;
                    }
                    if ui.button("Cancelar").clicked() {
                        closed = true;
                    }
                });
            }
        });

        if modal.should_close() && !accepted {
            closed = true;
        }

        if accepted {
            match dialog {
                Dialog::Name { value, action, .. } => self.apply_name(action, value.trim().to_string()),
                Dialog::Confirm { action, .. } => self.apply_confirm(action),
                Dialog::ImportCurl(st) => self.import_curl(st),
                Dialog::SaveAs(st) => self.save_as(st),
                Dialog::Environments(mut st) => {
                    for e in &mut st.envs {
                        e.values.retain(|v| !v.is_empty());
                    }
                    st.globals.retain(|v| !v.is_empty());
                    if self.store.active_env.is_some_and(|id| !st.envs.iter().any(|e| e.id == id)) {
                        self.store.active_env = None;
                    }
                    self.store.environments = st.envs;
                    self.store.globals = st.globals;
                    self.persist();
                    self.status = "Entornos guardados ✔".into();
                }
                Dialog::CollectionSettings(mut st) => {
                    st.variables.retain(|v| !v.is_empty());
                    if let Some(col) = self.store.collection_mut(st.id) {
                        col.variables = st.variables;
                        col.auth = st.auth;
                    }
                    self.persist();
                    self.status = "Colección guardada ✔".into();
                }
                Dialog::Code(_) => {}
            }
        } else if !closed && self.dialog.is_none() {
            self.dialog = Some(dialog);
        }
    }
}

/// Tabla editable clave/valor. Devuelve true si algo cambió.
fn kv_table(ui: &mut egui::Ui, id: &str, rows: &mut Vec<KeyValue>) -> bool {
    ensure_trailing(rows);
    let mut changed = false;
    let mut remove = None;
    let last = rows.len() - 1;
    let col_width = ((ui.available_width() - 90.0) / 2.0).max(120.0);
    let row_h = ui.spacing().interact_size.y;

    egui::ScrollArea::vertical().show(ui, |ui| {
        egui::Grid::new(id).num_columns(4).striped(true).spacing([8.0, 4.0]).show(ui, |ui| {
            ui.label("");
            ui.strong("Key");
            ui.strong("Value");
            ui.label("");
            ui.end_row();
            for (i, row) in rows.iter_mut().enumerate() {
                if i == last {
                    ui.label("");
                } else {
                    changed |= ui.checkbox(&mut row.enabled, "").changed();
                }
                changed |= ui.add_sized([col_width, row_h], TextEdit::singleline(&mut row.key).hint_text("Key")).changed();
                changed |= ui.add_sized([col_width, row_h], TextEdit::singleline(&mut row.value).hint_text("Value")).changed();
                if i == last {
                    ui.label("");
                } else if ui.small_button("🗑").on_hover_text("Quitar").clicked() {
                    remove = Some(i);
                }
                ui.end_row();
            }
        });
    });

    if let Some(i) = remove {
        rows.remove(i);
        changed = true;
    }
    changed
}

/// Tabla del body form-data: cada campo es texto o un archivo. Devuelve true si algo cambió.
fn form_table(ui: &mut egui::Ui, rows: &mut Vec<FormField>) -> bool {
    if rows.last().is_none_or(|r| !r.is_empty()) {
        rows.push(FormField { enabled: true, ..Default::default() });
    }
    let mut changed = false;
    let mut remove = None;
    let last = rows.len() - 1;
    let col_width = ((ui.available_width() - 200.0) / 2.0).max(120.0);
    let row_h = ui.spacing().interact_size.y;

    egui::ScrollArea::vertical().show(ui, |ui| {
        egui::Grid::new("form-data").num_columns(5).striped(true).spacing([8.0, 4.0]).show(ui, |ui| {
            ui.label("");
            ui.strong("Key");
            ui.strong("Tipo");
            ui.strong("Value");
            ui.label("");
            ui.end_row();
            for (i, row) in rows.iter_mut().enumerate() {
                if i == last {
                    ui.label("");
                } else {
                    changed |= ui.checkbox(&mut row.enabled, "").changed();
                }
                changed |= ui.add_sized([col_width, row_h], TextEdit::singleline(&mut row.key).hint_text("Key")).changed();
                egui::ComboBox::from_id_salt(("form-type", i))
                    .width(70.0)
                    .selected_text(if row.is_file { "Archivo" } else { "Texto" })
                    .show_ui(ui, |ui| {
                        changed |= ui.selectable_value(&mut row.is_file, false, "Texto").changed();
                        changed |= ui.selectable_value(&mut row.is_file, true, "Archivo").changed();
                    });
                if row.is_file {
                    ui.horizontal(|ui| {
                        let name = std::path::Path::new(&row.value)
                            .file_name()
                            .map_or_else(|| "(ningún archivo)".to_string(), |n| n.to_string_lossy().into_owned());
                        if ui.button("📂 Elegir…").clicked() {
                            if let Some(path) = rfd::FileDialog::new().set_title("Elegir archivo para enviar").pick_file() {
                                row.value = path.display().to_string();
                                changed = true;
                            }
                        }
                        ui.label(name).on_hover_text(&row.value);
                    });
                } else {
                    changed |= ui.add_sized([col_width, row_h], TextEdit::singleline(&mut row.value).hint_text("Value")).changed();
                }
                if i == last {
                    ui.label("");
                } else if ui.small_button("🗑").on_hover_text("Quitar").clicked() {
                    remove = Some(i);
                }
                ui.end_row();
            }
        });
    });

    if let Some(i) = remove {
        rows.remove(i);
        changed = true;
    }
    changed
}

impl eframe::App for BanconautasApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll_response();
        if self.dialog.is_none() && ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, Key::S)) {
            self.save();
        }
        if self.dialog.is_none()
            && self.pending.is_none()
            && self.draft.is_some()
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, Key::Enter))
        {
            self.start_send(&ctx);
        }

        egui::Panel::top("top").show(ui, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("● Banconautas").strong().size(18.0).color(ACCENT));
                ui.separator();
                let mut import_postman = false;
                ui.menu_button("⤓ Importar", |ui| {
                    if ui.button("Comando cURL…").clicked() {
                        self.dialog = Some(self.new_import_dialog());
                        ui.close();
                    }
                    if ui.button("Archivo de Postman (colección o entorno)…").clicked() {
                        import_postman = true;
                        ui.close();
                    }
                });
                if import_postman {
                    self.import_postman_file();
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let label = if self.dark { "☀ Tema claro" } else { "🌙 Tema oscuro" };
                    if ui.button(label).on_hover_text("Cambiar entre tema claro y oscuro").clicked() {
                        self.toggle_theme(&ctx);
                    }
                    ui.separator();
                    if ui.button("⚙ Entornos").on_hover_text("Entornos y variables globales").clicked() {
                        self.dialog = Some(self.env_dialog());
                    }
                    let current = self.store.active_environment().map_or_else(|| "Sin entorno".to_string(), |e| e.name.clone());
                    let mut env_changed = false;
                    egui::ComboBox::from_id_salt("active-env").width(160.0).selected_text(current).show_ui(ui, |ui| {
                        env_changed |= ui.selectable_value(&mut self.store.active_env, None, "Sin entorno").changed();
                        for e in &self.store.environments {
                            env_changed |= ui.selectable_value(&mut self.store.active_env, Some(e.id), &e.name).changed();
                        }
                    });
                    if env_changed {
                        self.persist();
                    }
                    ui.weak("Entorno:");
                });
            });
            ui.add_space(4.0);
        });

        egui::Panel::bottom("status").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.small(&self.status);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.small(RichText::new(self.path.display().to_string()).weak());
                });
            });
        });

        egui::Panel::left("sidebar").resizable(true).default_size(300.0).show(ui, |ui| self.sidebar(ui));

        egui::CentralPanel::default().show(ui, |ui| {
            if self.draft.is_some() {
                let h = ui.available_height();
                egui::Panel::bottom("response")
                    .resizable(true)
                    .default_size((h * 0.6).max(240.0))
                    .min_size((h * 0.35).max(180.0))
                    .max_size(h - 140.0)
                    .show(ui, |ui| self.response_view(ui));
                self.editor(ui);
            } else {
                self.welcome(ui);
            }
        });

        self.dialogs(&ctx);
    }
}
