// Interfaz gráfica de Banconautas.

use crate::checks;
use crate::codegen;
use crate::runner;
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
    Tests,
}

#[derive(PartialEq, Clone, Copy)]
enum RespTab {
    Body,
    Headers,
    Cookies,
    Tests,
}

/// Una pestaña abierta en el editor.
#[derive(Clone)]
struct TabState {
    opened: Opened,
    draft: Request,
    dirty: bool,
    shown: Option<u64>,
}

/// Ventana del Collection Runner.
struct RunnerState {
    col: u64,
    folder: Option<String>,
    title: String,
    total: usize,
    iterations: u32,
    delay_ms: u64,
    handle: Option<runner::RunHandle>,
    current: Option<String>,
    results: Vec<runner::RunResult>,
    vars_set: usize,
    finished: Option<bool>,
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
    /// Bodies grandes: una línea coloreada por fila (se dibujan solo las visibles).
    rows: Vec<LayoutJob>,
    warning: Option<String>,
    json: Option<serde_json::Value>,
    html: Option<format::HtmlPreview>,
}

enum NameAction {
    NewCollection,
    RenameCollection(u64),
    /// Colección y carpeta donde se crea.
    NewRequest(u64, String),
    RenameRequest(u64, u64),
    /// Colección y carpeta padre.
    NewFolder(u64, String),
    RenameFolder(u64, String),
}

enum ConfirmAction {
    DeleteCollection(u64),
    DeleteRequest(u64, u64),
    DeleteFolder(u64, String),
    CloseTab(usize),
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
    /// Mover un request a otra carpeta de su colección.
    MoveRequest { col: u64, req: u64, folder: String },
}

enum Action {
    Open(Opened),
    Show(Dialog),
    Run(u64, Option<String>),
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
    /// Pestañas abiertas. La activa se edita en opened/draft/dirty/shown y se copia aquí al cambiar.
    tabs: Vec<TabState>,
    active: usize,
    /// Resultados de tests por entrada del historial.
    test_results: std::collections::HashMap<u64, Vec<checks::TestResult>>,
    runner: Option<RunnerState>,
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
        rows: vec![],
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
            } else if t.len() <= format::MAX_COLORED {
                v.rows = format::split_lines(&format::highlight(fmt, &t, font.clone(), pal));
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

/// Extensión de archivo para guardar un body binario.
fn binary_extension(content_type: &str) -> &'static str {
    let ct = content_type.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    match ct.as_str() {
        "image/png" => "png",
        "image/jpeg" | "image/jpg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/bmp" => "bmp",
        "image/x-icon" | "image/vnd.microsoft.icon" => "ico",
        "application/pdf" => "pdf",
        "application/zip" => "zip",
        "application/gzip" | "application/x-gzip" => "gz",
        _ => "bin",
    }
}

fn new_request_dialog(col: u64, folder: &str) -> Action {
    Action::Show(Dialog::Name {
        title: if folder.is_empty() { "Nuevo request".into() } else { format!("Nuevo request en «{}»", folder.replace('/', " / ")) },
        value: "Nuevo request".into(),
        action: NameAction::NewRequest(col, folder.to_string()),
    })
}

fn new_folder_dialog(col: u64, parent: &str) -> Action {
    Action::Show(Dialog::Name {
        title: if parent.is_empty() { "Nueva carpeta".into() } else { format!("Nueva subcarpeta en «{}»", parent.replace('/', " / ")) },
        value: "Nueva carpeta".into(),
        action: NameAction::NewFolder(col, parent.to_string()),
    })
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
            tabs: vec![],
            active: 0,
            test_results: Default::default(),
            runner: None,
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
        if self.pending.is_some() {
            self.status = "Espera a que termine el envío en curso (o cancélalo).".into();
            return;
        }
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
                let col = p.source.map(|(c, _)| c);
                // Tests y variables a guardar, con las variables tal como estaban al enviar.
                let mut tests = vec![];
                let mut saved = vec![];
                if let Ok(resp) = &result {
                    tests = checks::run_tests(&p.request.tests, resp, &Vars::for_store(&self.store, col));
                    for (scope, name, value) in checks::run_extractions(&p.request.extract, resp) {
                        let place = checks::set_var(&mut self.store, col, scope, &name, &value);
                        saved.push(format!("{{{{{name}}}}} → {place}"));
                    }
                }
                let id = self.history.push(p.source, p.request, result);
                if !tests.is_empty() {
                    let failed = tests.iter().filter(|t| !t.passed).count();
                    self.status = if failed == 0 {
                        format!("✔ {} test(s) correctos", tests.len())
                    } else {
                        format!("✖ {failed} de {} test(s) fallaron", tests.len())
                    };
                    self.test_results.insert(id, tests);
                }
                if !saved.is_empty() {
                    self.status = format!("{}  ·  Variables guardadas: {}", self.status, saved.join(", ")).trim_start_matches("  ·  ").to_string();
                    self.persist();
                }
                if self.opened == Some(p.origin) {
                    self.shown = Some(id);
                }
                for t in self.tabs.iter_mut().filter(|t| t.opened == p.origin) {
                    t.shown = Some(id);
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
            if !entry.request.tests.iter().all(|t| !t.enabled) {
                let results = self
                    .test_results
                    .entry(entry.id)
                    .or_insert_with(|| checks::run_tests(&entry.request.tests, &resp, &Vars::for_store(&self.store, entry.source.map(|(c, _)| c))));
                let passed = results.iter().filter(|t| t.passed).count();
                let dark = ui.visuals().dark_mode;
                let color = if passed == results.len() { status_color(dark, 200) } else { status_color(dark, 500) };
                ui.selectable_value(&mut self.resp_tab, RespTab::Tests, RichText::new(format!("Tests ({passed}/{})", results.len())).color(color));
            }
        });

        if self.resp_tab == RespTab::Tests {
            let Some(results) = self.test_results.get(&entry.id) else {
                ui.add_space(10.0);
                ui.weak("Este request no tiene tests. Añádelos en la pestaña Tests del request.");
                return;
            };
            let dark = ui.visuals().dark_mode;
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                for t in results {
                    ui.horizontal(|ui| {
                        let (icon, color) = if t.passed { ("✔ PASA", status_color(dark, 200)) } else { ("✖ FALLA", status_color(dark, 500)) };
                        ui.add_sized([70.0, 18.0], egui::Label::new(RichText::new(icon).strong().color(color)));
                        ui.label(&t.name);
                        ui.weak(format!("— {}", t.detail));
                    });
                }
            });
            return;
        }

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

        if let Some(bytes) = resp.bytes.clone() {
            self.binary_view(ui, entry.id, &resp, &bytes);
            return;
        }
        if resp.body.is_empty() && resp.size == 0 {
            ui.add_space(10.0);
            ui.weak("La respuesta no tiene body.");
            return;
        }
        if resp.body.is_empty() && resp.size > 0 {
            ui.add_space(10.0);
            ui.weak(format!(
                "Contenido binario ({}, {}). No se guarda en el historial: vuelve a enviar el request para verlo.",
                resp.header("content-type").unwrap_or("tipo desconocido"),
                http::format_size(resp.size)
            ));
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

        // Cada respuesta tiene su propio scroll (si no, la siguiente se abre a media página).
        ui.push_id(("body-view", view.key.0), |ui| match (self.view_mode, effective) {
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
                None if !view.rows.is_empty() => code_block(ui, |ui| {
                    // Body grande: solo se dibujan las filas visibles.
                    let gutter = format::palette(dark).gutter;
                    let font = TextStyle::Monospace.resolve(ui.style());
                    let row_h = ui.fonts_mut(|f| f.row_height(&font));
                    let width = view.rows.len().to_string().len();
                    egui::ScrollArea::both().auto_shrink([false, false]).show_rows(ui, row_h, view.rows.len(), |ui, range| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        for i in range {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 12.0;
                                ui.add(
                                    egui::Label::new(RichText::new(format!("{:>width$}", i + 1)).monospace().color(gutter))
                                        .selectable(false),
                                );
                                ui.add(egui::Label::new(view.rows[i].clone()).selectable(true).wrap_mode(TextWrapMode::Extend));
                            });
                        }
                    });
                }),
                None => read_only_text(ui, &view.text, false),
            },
        });
    }

    /// Respuesta binaria: la imagen si lo es, y siempre la opción de guardarla.
    fn binary_view(&mut self, ui: &mut egui::Ui, id: u64, resp: &HttpResponse, bytes: &std::sync::Arc<Vec<u8>>) {
        let ct = resp.header("content-type").unwrap_or("application/octet-stream").to_string();
        let image = resp.image_type();
        let mut save = false;
        ui.horizontal(|ui| {
            ui.label(RichText::new(if image.is_some() { "🖼 Imagen" } else { "📦 Contenido binario" }).strong());
            ui.weak(format!("{ct} · {}", http::format_size(bytes.len())));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("💾 Guardar").on_hover_text("Guardar el archivo recibido").clicked() {
                    save = true;
                }
            });
        });
        ui.add_space(4.0);
        if save {
            let ext = binary_extension(&ct);
            if let Some(path) = rfd::FileDialog::new().set_title("Guardar respuesta").set_file_name(format!("respuesta.{ext}")).save_file() {
                self.status = match std::fs::write(&path, bytes.as_slice()) {
                    Ok(()) => format!("Archivo guardado en {}", path.display()),
                    Err(e) => format!("No se pudo guardar: {e}"),
                };
            }
        }
        match image {
            Some(kind) => code_block(ui, |ui| {
                egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
                    let uri = format!("bytes://respuesta-{id}.{}", kind.replace("x-icon", "ico").replace("vnd.microsoft.icon", "ico"));
                    let img = egui::Image::from_bytes(uri, egui::load::Bytes::Shared(bytes.clone().as_slice().into()))
                        .max_size(ui.available_size())
                        .fit_to_original_size(1.0)
                        .show_loading_spinner(true);
                    ui.add(img);
                });
            }),
            None => {
                ui.add_space(10.0);
                ui.weak("Esta respuesta no es texto ni una imagen. Usa «Guardar» para descargar el archivo y abrirlo con su programa.");
            }
        }
    }

    // ---------- Acciones ----------

    /// Copia el estado de la pestaña activa a la lista de pestañas.
    fn sync_active(&mut self) {
        if let (Some(opened), Some(draft)) = (self.opened, self.draft.as_ref()) {
            if let Some(t) = self.tabs.get_mut(self.active) {
                *t = TabState { opened, draft: draft.clone(), dirty: self.dirty, shown: self.shown };
            }
        }
    }

    /// Carga la pestaña `i` en el editor (sin guardar la anterior).
    fn load_tab(&mut self, i: usize) {
        let Some(t) = self.tabs.get(i).cloned() else { return };
        self.active = i;
        self.opened = Some(t.opened);
        self.draft = Some(t.draft);
        self.dirty = t.dirty;
        self.shown = t.shown;
    }

    fn activate(&mut self, i: usize) {
        if i != self.active {
            self.sync_active();
            self.load_tab(i);
        }
    }

    fn clear_editor(&mut self) {
        self.tabs.clear();
        self.active = 0;
        self.opened = None;
        self.draft = None;
        self.shown = None;
        self.dirty = false;
    }

    /// Cierra la pestaña `i`; si tiene cambios sin guardar, pregunta antes (salvo `force`).
    fn close_tab(&mut self, i: usize, force: bool) {
        self.sync_active();
        let Some(tab) = self.tabs.get(i) else { return };
        if tab.dirty && !force {
            self.dialog = Some(Dialog::Confirm {
                message: format!("«{}» tiene cambios sin guardar. ¿Cerrar y descartarlos?", tab.draft.name),
                action: ConfirmAction::CloseTab(i),
            });
            return;
        }
        self.tabs.remove(i);
        if self.tabs.is_empty() {
            self.clear_editor();
            return;
        }
        let next = if i < self.active || self.active >= self.tabs.len() { self.active.saturating_sub(1) } else { self.active };
        self.load_tab(next.min(self.tabs.len() - 1));
    }

    /// Cierra (sin preguntar) las pestañas que cumplan `pred`.
    fn close_tabs_where(&mut self, pred: impl Fn(Opened) -> bool) {
        self.sync_active();
        let active = self.opened;
        self.tabs.retain(|t| !pred(t.opened));
        if self.tabs.is_empty() {
            self.clear_editor();
            return;
        }
        let i = active.and_then(|o| self.tabs.iter().position(|t| t.opened == o)).unwrap_or(0);
        self.load_tab(i);
    }

    fn open(&mut self, target: Opened) {
        self.sync_active();
        if let Some(i) = self.tabs.iter().position(|t| t.opened == target) {
            self.load_tab(i);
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
        if draft.params.iter().all(KeyValue::is_empty) {
            draft.params = params_from_url(&draft.url);
        }
        ensure_trailing(&mut draft.params);
        ensure_trailing(&mut draft.headers);
        ensure_trailing(&mut draft.urlencoded);
        self.tabs.push(TabState { opened: target, draft, dirty: false, shown });
        self.load_tab(self.tabs.len() - 1);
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
            Action::Open(target) => self.open(target),
            Action::Show(d) => self.dialog = Some(d),
            Action::Run(col, folder) => self.open_runner(col, folder),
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
                self.close_tabs_where(|o| o == Opened::History(h));
                if self.shown == Some(h) {
                    self.shown = None;
                }
                for t in self.tabs.iter_mut().filter(|t| t.shown == Some(h)) {
                    t.shown = None;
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
            NameAction::NewRequest(c, folder) => {
                let id = self.store.new_id();
                if let Some(col) = self.store.collection_mut(c) {
                    let mut req = Request::new(id, name);
                    req.folder = folder;
                    col.requests.push(req);
                    self.persist();
                    self.side_tab = SideTab::Collections;
                    self.open(Opened::Saved(c, id));
                }
                return;
            }
            NameAction::RenameRequest(c, r) => {
                if let Some(req) = self.store.request_mut(c, r) {
                    req.name = name.clone();
                }
                if self.selected() == Some((c, r)) {
                    if let Some(d) = self.draft.as_mut() {
                        d.name = name.clone();
                    }
                }
                for t in self.tabs.iter_mut().filter(|t| t.opened == Opened::Saved(c, r)) {
                    t.draft.name = name.clone();
                }
            }
            NameAction::NewFolder(c, parent) => {
                let path = normalize_folder(&format!("{parent}/{}", name.replace('/', "-")));
                if let Some(col) = self.store.collection_mut(c) {
                    if !col.all_folders().contains(&path) {
                        col.folders.push(path);
                    }
                }
            }
            NameAction::RenameFolder(c, old) => {
                let new = normalize_folder(&format!("{}/{}", folder_parent(&old), name.replace('/', "-")));
                let rename = |f: &str| -> String {
                    let f = normalize_folder(f);
                    if f == old {
                        new.clone()
                    } else if let Some(rest) = f.strip_prefix(&format!("{old}/")) {
                        format!("{new}/{rest}")
                    } else {
                        f
                    }
                };
                if let Some(col) = self.store.collection_mut(c) {
                    for r in &mut col.requests {
                        r.folder = rename(&r.folder);
                    }
                    for f in &mut col.folders {
                        *f = rename(f);
                    }
                }
                // Las pestañas abiertas también cambian de carpeta.
                if let (Some(Opened::Saved(tc, _)), Some(d)) = (self.opened, self.draft.as_mut()) {
                    if tc == c {
                        d.folder = rename(&d.folder);
                    }
                }
                for t in self.tabs.iter_mut() {
                    if matches!(t.opened, Opened::Saved(tc, _) if tc == c) {
                        t.draft.folder = rename(&t.draft.folder);
                    }
                }
            }
        }
        self.persist();
    }

    fn move_request(&mut self, col: u64, req: u64, folder: String) {
        let folder = normalize_folder(&folder);
        if let Some(r) = self.store.request_mut(col, req) {
            r.folder = folder.clone();
        }
        if self.selected() == Some((col, req)) {
            if let Some(d) = self.draft.as_mut() {
                d.folder = folder.clone();
            }
        }
        for t in self.tabs.iter_mut().filter(|t| t.opened == Opened::Saved(col, req)) {
            t.draft.folder = folder.clone();
        }
        self.persist();
        self.status = if folder.is_empty() { "Movido a la raíz de la colección".into() } else { format!("Movido a «{folder}»") };
    }

    fn open_runner(&mut self, col: u64, folder: Option<String>) {
        if self.runner.as_ref().is_some_and(|r| r.handle.is_some()) {
            self.status = "Ya hay una ejecución del Runner en curso.".into();
            return;
        }
        let Some(c) = self.store.collection(col) else { return };
        let title = match &folder {
            Some(f) => format!("{} / {}", c.name, f.replace('/', " / ")),
            None => c.name.clone(),
        };
        let total = c.requests_in(folder.as_deref()).len();
        self.runner = Some(RunnerState {
            col,
            folder,
            title,
            total,
            iterations: 1,
            delay_ms: 0,
            handle: None,
            current: None,
            results: vec![],
            vars_set: 0,
            finished: None,
        });
    }

    fn apply_confirm(&mut self, action: ConfirmAction) {
        match action {
            ConfirmAction::DeleteCollection(c) => {
                self.store.collections.retain(|x| x.id != c);
                self.close_tabs_where(|o| matches!(o, Opened::Saved(sc, _) if sc == c));
                self.persist();
            }
            ConfirmAction::DeleteRequest(c, r) => {
                if let Some(col) = self.store.collection_mut(c) {
                    col.requests.retain(|x| x.id != r);
                }
                self.close_tabs_where(|o| o == Opened::Saved(c, r));
                self.persist();
            }
            ConfirmAction::DeleteFolder(c, folder) => {
                let mut removed = vec![];
                if let Some(col) = self.store.collection_mut(c) {
                    removed = col.requests.iter().filter(|r| is_in_folder(&r.folder, &folder)).map(|r| r.id).collect();
                    col.requests.retain(|r| !is_in_folder(&r.folder, &folder));
                    col.folders.retain(|f| !is_in_folder(f, &folder));
                }
                self.close_tabs_where(|o| matches!(o, Opened::Saved(sc, r) if sc == c && removed.contains(&r)));
                self.persist();
            }
            ConfirmAction::CloseTab(i) => self.close_tab(i, true),
            ConfirmAction::ClearHistory => {
                self.history.entries.clear();
                self.close_tabs_where(|o| matches!(o, Opened::History(_)));
                for t in self.tabs.iter_mut() {
                    t.shown = None;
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
        self.open(Opened::Saved(col_id, req_id));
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
            // La pestaña del historial pasa a ser la del request guardado (conserva la respuesta).
            if let Some(mut draft) = self.store.request(col_id, req_id).cloned() {
                ensure_trailing(&mut draft.params);
                ensure_trailing(&mut draft.headers);
                ensure_trailing(&mut draft.urlencoded);
                self.opened = Some(Opened::Saved(col_id, req_id));
                self.draft = Some(draft);
                self.dirty = false;
                self.sync_active();
            }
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
                let visible: Vec<u64> = col
                    .requests
                    .iter()
                    .filter(|r| col_match || r.name.to_lowercase().contains(&filter) || r.url.to_lowercase().contains(&filter))
                    .map(|r| r.id)
                    .collect();
                if !filter.is_empty() && !col_match && visible.is_empty() {
                    continue;
                }

                let header = egui::CollapsingHeader::new(RichText::new(format!("📁 {}", col.name)).strong())
                    .id_salt(("col", col.id))
                    .default_open(true)
                    .open(if filter.is_empty() { None } else { Some(true) });

                let all = col.all_folders();
                let resp = header.show(ui, |ui| {
                    self.folder_tree(ui, col, "", &all, &visible, filter.is_empty() || col_match, actions);
                    if col.requests.is_empty() && all.is_empty() {
                        ui.weak("Colección vacía.");
                    }
                    if ui.small_button("➕ Añadir request").clicked() {
                        actions.push(new_request_dialog(col.id, ""));
                    }
                });

                resp.header_response.context_menu(|ui| {
                    if ui.button("➕ Añadir request").clicked() {
                        actions.push(new_request_dialog(col.id, ""));
                        ui.close();
                    }
                    if ui.button("📂 Nueva carpeta").clicked() {
                        actions.push(new_folder_dialog(col.id, ""));
                        ui.close();
                    }
                    if ui.button("▶ Ejecutar colección (Runner)").clicked() {
                        actions.push(Action::Run(col.id, None));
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

    /// Contenido de una carpeta: sus subcarpetas (plegables) y luego sus requests.
    #[allow(clippy::too_many_arguments)]
    fn folder_tree(
        &self,
        ui: &mut egui::Ui,
        col: &Collection,
        folder: &str,
        all: &[String],
        visible: &[u64],
        show_empty: bool,
        actions: &mut Vec<Action>,
    ) {
        let filtering = !self.filter.is_empty();
        for sub in Collection::subfolders(folder, all) {
            let has_visible = col.requests.iter().any(|r| visible.contains(&r.id) && is_in_folder(&r.folder, sub));
            if !has_visible && !show_empty {
                continue;
            }
            let count = col.requests.iter().filter(|r| is_in_folder(&r.folder, sub)).count();
            let header = egui::CollapsingHeader::new(format!("📂 {}", folder_name(sub)))
                .id_salt(("folder", col.id, sub.as_str()))
                .default_open(false)
                .open(if filtering { Some(true) } else { None });
            let resp = header.show(ui, |ui| {
                self.folder_tree(ui, col, sub, all, visible, show_empty, actions);
                if count == 0 {
                    ui.weak("Carpeta vacía.");
                }
            });
            resp.header_response.on_hover_text(format!("{count} request(s)")).context_menu(|ui| {
                if ui.button("➕ Añadir request").clicked() {
                    actions.push(new_request_dialog(col.id, sub));
                    ui.close();
                }
                if ui.button("📂 Nueva subcarpeta").clicked() {
                    actions.push(new_folder_dialog(col.id, sub));
                    ui.close();
                }
                if ui.add_enabled(count > 0, egui::Button::new("▶ Ejecutar carpeta (Runner)")).clicked() {
                    actions.push(Action::Run(col.id, Some(sub.clone())));
                    ui.close();
                }
                if ui.button("✏ Renombrar").clicked() {
                    actions.push(Action::Show(Dialog::Name {
                        title: "Renombrar carpeta".into(),
                        value: folder_name(sub).to_string(),
                        action: NameAction::RenameFolder(col.id, sub.clone()),
                    }));
                    ui.close();
                }
                if ui.button("🗑 Eliminar").clicked() {
                    actions.push(Action::Show(Dialog::Confirm {
                        message: format!("¿Eliminar la carpeta «{}» y sus {count} request(s)?", folder_name(sub)),
                        action: ConfirmAction::DeleteFolder(col.id, sub.clone()),
                    }));
                    ui.close();
                }
            });
        }

        for req in col.requests.iter().filter(|r| normalize_folder(&r.folder) == folder && visible.contains(&r.id)) {
            let selected = self.selected() == Some((col.id, req.id));
            let open_tab = self.tabs.iter().any(|t| t.opened == Opened::Saved(col.id, req.id));
            ui.horizontal(|ui| {
                method_label(ui, &req.method);
                let text = if open_tab && !selected { RichText::new(&req.name).italics() } else { RichText::new(&req.name) };
                let r = ui.selectable_label(selected, text);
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
                    if ui.button("📂 Mover a carpeta…").clicked() {
                        actions.push(Action::Show(Dialog::MoveRequest { col: col.id, req: req.id, folder: normalize_folder(&req.folder) }));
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
            let n = draft.tests.iter().filter(|t| t.enabled).count() + draft.extract.iter().filter(|e| e.enabled).count();
            ui.selectable_value(&mut self.tab, Tab::Tests, label("Tests", n));
        });
        ui.separator();

        match self.tab {
            Tab::Params => {
                if kv_table(ui, "params", &mut draft.params) {
                    draft.url = url_with_params(&draft.url, &draft.params);
                    changed = true;
                }
            }
            Tab::Tests => {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    changed |= tests_editor(ui, &mut draft.tests, &mut draft.extract);
                });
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
            Dialog::MoveRequest { col, folder, .. } => {
                ui.set_width(380.0);
                ui.heading("Mover a carpeta");
                ui.add_space(6.0);
                let folders = self.store.collection(*col).map(Collection::all_folders).unwrap_or_default();
                let shown = |f: &str| if f.is_empty() { "(raíz de la colección)".to_string() } else { f.replace('/', " / ") };
                egui::ComboBox::from_id_salt("move-folder").width(340.0).selected_text(shown(folder)).show_ui(ui, |ui| {
                    ui.selectable_value(folder, String::new(), shown(""));
                    for f in &folders {
                        ui.selectable_value(folder, f.clone(), shown(f));
                    }
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.add(primary("Mover")).clicked() {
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
                Dialog::MoveRequest { col, req, folder } => self.move_request(col, req, folder),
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

/// Editor de tests (comprobaciones) y de variables a guardar desde la respuesta.
fn tests_editor(ui: &mut egui::Ui, tests: &mut Vec<TestRule>, extract: &mut Vec<Extraction>) -> bool {
    let mut changed = false;
    ui.add_space(4.0);
    ui.strong("Comprobaciones");
    ui.weak("Se evalúan al recibir la respuesta. Ejemplo: Status code es igual a 200. En los valores puedes usar {{variables}}.");
    ui.add_space(4.0);
    let mut remove = None;
    egui::Grid::new("tests-grid").num_columns(6).spacing([6.0, 4.0]).show(ui, |ui| {
        for (i, t) in tests.iter_mut().enumerate() {
            changed |= ui.checkbox(&mut t.enabled, "").changed();
            egui::ComboBox::from_id_salt(("test-target", i)).width(110.0).selected_text(t.target.label()).show_ui(ui, |ui| {
                for target in TestTarget::ALL {
                    changed |= ui.selectable_value(&mut t.target, target, target.label()).changed();
                }
            });
            if t.target.needs_path() {
                let hint = if t.target == TestTarget::Json { "ruta, p. ej. data.items[0].id" } else { "nombre del header" };
                changed |= ui.add_sized([180.0, 20.0], TextEdit::singleline(&mut t.path).hint_text(hint)).changed();
            } else {
                ui.label("");
            }
            egui::ComboBox::from_id_salt(("test-op", i)).width(110.0).selected_text(t.op.label()).show_ui(ui, |ui| {
                for op in TestOp::ALL {
                    changed |= ui.selectable_value(&mut t.op, op, op.label()).changed();
                }
            });
            if t.op.needs_value() {
                changed |= ui.add_sized([140.0, 20.0], TextEdit::singleline(&mut t.expected).hint_text("valor esperado")).changed();
            } else {
                ui.label("");
            }
            if ui.small_button("🗑").on_hover_text("Quitar").clicked() {
                remove = Some(i);
            }
            ui.end_row();
        }
    });
    if let Some(i) = remove {
        tests.remove(i);
        changed = true;
    }
    ui.horizontal(|ui| {
        if ui.button("➕ Añadir comprobación").clicked() {
            tests.push(TestRule::default());
            changed = true;
        }
        if ui.button("➕ JSON existe").on_hover_text("Comprobar que un campo del JSON existe").clicked() {
            tests.push(TestRule { target: TestTarget::Json, op: TestOp::Exists, expected: String::new(), ..Default::default() });
            changed = true;
        }
        if ui.button("➕ Tiempo < 1000 ms").clicked() {
            tests.push(TestRule { target: TestTarget::Time, op: TestOp::Less, expected: "1000".into(), ..Default::default() });
            changed = true;
        }
    });

    ui.add_space(10.0);
    ui.separator();
    ui.strong("Guardar en variables");
    ui.weak("Toma un dato de la respuesta y lo guarda como variable. Ejemplo: el token del login, para usarlo luego como {{token}}.");
    ui.add_space(4.0);
    let mut remove = None;
    egui::Grid::new("extract-grid").num_columns(6).spacing([6.0, 4.0]).show(ui, |ui| {
        for (i, e) in extract.iter_mut().enumerate() {
            changed |= ui.checkbox(&mut e.enabled, "").changed();
            changed |= ui.add_sized([120.0, 20.0], TextEdit::singleline(&mut e.variable).hint_text("variable")).changed();
            ui.label("←");
            ui.horizontal(|ui| {
                egui::ComboBox::from_id_salt(("extract-source", i)).width(110.0).selected_text(e.source.label()).show_ui(ui, |ui| {
                    for source in TestTarget::ALL {
                        changed |= ui.selectable_value(&mut e.source, source, source.label()).changed();
                    }
                });
                if e.source.needs_path() {
                    let hint = if e.source == TestTarget::Json { "ruta, p. ej. data.token" } else { "nombre del header" };
                    changed |= ui.add_sized([180.0, 20.0], TextEdit::singleline(&mut e.path).hint_text(hint)).changed();
                }
            });
            egui::ComboBox::from_id_salt(("extract-scope", i)).width(120.0).selected_text(e.scope.label()).show_ui(ui, |ui| {
                for scope in VarScope::ALL {
                    changed |= ui.selectable_value(&mut e.scope, scope, scope.label()).changed();
                }
            });
            if ui.small_button("🗑").on_hover_text("Quitar").clicked() {
                remove = Some(i);
            }
            ui.end_row();
        }
    });
    if let Some(i) = remove {
        extract.remove(i);
        changed = true;
    }
    if ui.button("➕ Añadir variable").clicked() {
        extract.push(Extraction::default());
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
        if self.dialog.is_none() && !self.tabs.is_empty() && ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, Key::W)) {
            self.close_tab(self.active, false);
        }
        self.poll_runner();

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
                egui::Panel::top("tab-bar").show(ui, |ui| self.tab_bar(ui));
                let h = ui.available_height();
                egui::Panel::bottom("response")
                    .resizable(true)
                    .default_size((h * 0.6).max(240.0))
                    .min_size((h * 0.35).max(180.0))
                    .max_size(h - 140.0)
                    .show(ui, |ui| {
                        // Sin esto el panel se encoge al contenido (p. ej. «Pulsa Enviar…») y se queda pequeño.
                        ui.set_min_height(ui.max_rect().height());
                        self.response_view(ui)
                    });
                self.editor(ui);
            } else {
                self.welcome(ui);
            }
        });

        self.runner_window(&ctx);
        self.dialogs(&ctx);
    }
}

impl BanconautasApp {
    /// Barra de pestañas de requests abiertos.
    fn tab_bar(&mut self, ui: &mut egui::Ui) {
        let mut activate = None;
        let mut close = None;
        let dark = ui.visuals().dark_mode;
        egui::ScrollArea::horizontal().id_salt("tabs-scroll").show(ui, |ui| {
            ui.horizontal(|ui| {
                for (i, t) in self.tabs.iter().enumerate() {
                    let is_active = i == self.active;
                    let (draft, dirty) = match (&self.draft, is_active) {
                        (Some(d), true) => (d, self.dirty),
                        _ => (&t.draft, t.dirty),
                    };
                    let mut job = LayoutJob::default();
                    let font = TextStyle::Small.resolve(ui.style());
                    let short = if draft.method == "DELETE" { "DEL" } else { draft.method.as_str() };
                    job.append(short, 0.0, egui::TextFormat::simple(font.clone(), method_color(dark, &draft.method)));
                    let mut name: String = draft.name.chars().take(28).collect();
                    if draft.name.chars().count() > 28 {
                        name.push('…');
                    }
                    if matches!(t.opened, Opened::History(_)) {
                        name = format!("🕘 {name}");
                    }
                    if dirty {
                        name.push_str(" ●");
                    }
                    job.append(&name, 6.0, egui::TextFormat::simple(TextStyle::Body.resolve(ui.style()), ui.visuals().text_color()));
                    let r = ui.selectable_label(is_active, job).on_hover_text(if draft.url.is_empty() { "(sin URL)" } else { draft.url.as_str() });
                    if r.clicked() {
                        activate = Some(i);
                    }
                    if r.middle_clicked() {
                        close = Some(i);
                    }
                    if ui.small_button("✕").on_hover_text("Cerrar (Ctrl+W)").clicked() {
                        close = Some(i);
                    }
                    ui.separator();
                }
            });
        });
        if let Some(i) = activate {
            self.activate(i);
        }
        if let Some(i) = close {
            self.close_tab(i, false);
        }
    }

    fn poll_runner(&mut self) {
        let Some(run) = self.runner.as_mut() else { return };
        let Some(handle) = &run.handle else { return };
        let mut sets = vec![];
        let mut finished = None;
        while let Ok(msg) = handle.rx.try_recv() {
            match msg {
                runner::RunMsg::Running { iteration, index, name } => {
                    run.current = Some(format!("Iteración {iteration} · {}/{} · {name}", index + 1, run.total));
                }
                runner::RunMsg::Done(r) => run.results.push(r),
                runner::RunMsg::VarSet { scope, name, value } => sets.push((scope, name, value)),
                runner::RunMsg::Finished { cancelled } => finished = Some(cancelled),
            }
        }
        let col = run.col;
        run.vars_set += sets.len();
        if let Some(cancelled) = finished {
            run.handle = None;
            run.current = None;
            run.finished = Some(cancelled);
        }
        for (scope, name, value) in &sets {
            checks::set_var(&mut self.store, Some(col), *scope, name, value);
        }
        if !sets.is_empty() {
            self.persist();
        }
    }

    fn runner_window(&mut self, ctx: &egui::Context) {
        let Some(run) = self.runner.as_mut() else { return };
        let mut open = true;
        let mut start = false;
        let dark = ctx.global_style().visuals.dark_mode;
        egui::Window::new(format!("▶ Runner · {}", run.title))
            .id(egui::Id::unique("runner-window"))
            .open(&mut open)
            .default_size([640.0, 480.0])
            .resizable(true)
            .collapsible(false)
            .show(ctx, |ui| {
                let running = run.handle.is_some();
                ui.horizontal(|ui| {
                    ui.add_enabled_ui(!running, |ui| {
                        ui.label("Iteraciones:");
                        ui.add(egui::DragValue::new(&mut run.iterations).range(1..=100));
                        ui.label("Espera entre requests (ms):");
                        ui.add(egui::DragValue::new(&mut run.delay_ms).range(0..=60_000).speed(10));
                    });
                });
                ui.horizontal(|ui| {
                    if running {
                        ui.spinner();
                        ui.label(run.current.clone().unwrap_or_default());
                        if ui.button("■ Detener").clicked() {
                            if let Some(h) = &run.handle {
                                h.cancel();
                            }
                        }
                    } else {
                        let label = if run.results.is_empty() { "▶ Ejecutar" } else { "▶ Ejecutar de nuevo" };
                        let btn = egui::Button::new(RichText::new(label).color(Color32::WHITE)).fill(ACCENT);
                        if ui.add_enabled(run.total > 0, btn).clicked() {
                            start = true;
                        }
                        ui.weak(format!("{} request(s) en orden; las variables guardadas pasan al siguiente.", run.total));
                    }
                });
                if run.total == 0 {
                    ui.weak("No hay requests que ejecutar.");
                }

                if !run.results.is_empty() {
                    let ok = run.results.iter().filter(|r| r.passed()).count();
                    let tests: usize = run.results.iter().map(|r| r.tests.len()).sum();
                    let tests_ok: usize = run.results.iter().map(|r| r.tests.iter().filter(|t| t.passed).count()).sum();
                    let total_ms: u64 = run.results.iter().map(|r| r.elapsed_ms).sum();
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(format!("✔ {ok} correctos")).strong().color(status_color(dark, 200)));
                        let failed = run.results.len() - ok;
                        if failed > 0 {
                            ui.label(RichText::new(format!("✖ {failed} con fallos")).strong().color(status_color(dark, 500)));
                        }
                        ui.weak(format!("· tests {tests_ok}/{tests} · {total_ms} ms en total"));
                        if run.vars_set > 0 {
                            ui.weak(format!("· {} variable(s) guardadas", run.vars_set));
                        }
                        match run.finished {
                            Some(true) => {
                                ui.weak("· detenido");
                            }
                            Some(false) => {
                                ui.weak("· terminado");
                            }
                            None => {}
                        }
                    });
                    ui.separator();
                    egui::ScrollArea::vertical().auto_shrink([false, false]).stick_to_bottom(running).show(ui, |ui| {
                        for (n, r) in run.results.iter().enumerate() {
                            ui.horizontal(|ui| {
                                let (icon, color) = if r.passed() { ("✔", status_color(dark, 200)) } else { ("✖", status_color(dark, 500)) };
                                ui.label(RichText::new(icon).strong().color(color));
                                ui.weak(format!("{}.", n + 1));
                                method_label(ui, &r.method);
                                ui.label(RichText::new(&r.name).strong()).on_hover_text(&r.url);
                                match (r.status, &r.error) {
                                    (Some(s), _) => {
                                        ui.label(RichText::new(s.to_string()).strong().color(status_color(dark, s)));
                                        ui.weak(format!("{} ms", r.elapsed_ms));
                                    }
                                    (None, Some(e)) => {
                                        ui.colored_label(ERROR_RED, e);
                                    }
                                    _ => {}
                                }
                                if run.iterations > 1 {
                                    ui.weak(format!("(iteración {})", r.iteration));
                                }
                            });
                            for t in &r.tests {
                                ui.horizontal(|ui| {
                                    ui.add_space(28.0);
                                    let color = if t.passed { status_color(dark, 200) } else { status_color(dark, 500) };
                                    ui.label(RichText::new(if t.passed { "✔" } else { "✖" }).color(color));
                                    ui.label(RichText::new(&t.name).small());
                                    if !t.passed {
                                        ui.weak(RichText::new(format!("— {}", t.detail)).small());
                                    }
                                });
                            }
                        }
                    });
                }
            });

        if start {
            run.results.clear();
            run.vars_set = 0;
            run.finished = None;
            let repaint = ctx.clone();
            run.handle = Some(runner::start(
                self.store.clone(),
                run.col,
                run.folder.clone(),
                run.iterations,
                run.delay_ms,
                move || repaint.request_repaint(),
            ));
        }
        if !open {
            if let Some(h) = run.handle.as_ref() {
                h.cancel();
            }
            self.runner = None;
        }
    }
}
