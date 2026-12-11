// Modelo de datos: colecciones, requests y su persistencia en disco (JSON).

use crate::curl::ParsedCurl;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

pub const METHODS: [&str; 7] = ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"];

fn yes() -> bool {
    true
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct KeyValue {
    pub key: String,
    pub value: String,
    #[serde(default = "yes")]
    pub enabled: bool,
}

impl KeyValue {
    pub fn new(key: impl Into<String>, value: impl Into<String>) -> Self {
        Self { key: key.into(), value: value.into(), enabled: true }
    }
    pub fn empty() -> Self {
        Self::new("", "")
    }
    pub fn is_empty(&self) -> bool {
        self.key.trim().is_empty() && self.value.trim().is_empty()
    }
}

/// Autenticación de un request o de una colección.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Auth {
    /// Usa la auth de la colección (solo en requests).
    #[default]
    Inherit,
    None,
    Bearer { token: String },
    Basic { username: String, password: String },
    ApiKey { key: String, value: String, in_query: bool },
}

impl Auth {
    pub fn label(&self) -> &'static str {
        match self {
            Auth::Inherit => "Heredar de la colección",
            Auth::None => "Sin autenticación",
            Auth::Bearer { .. } => "Bearer Token",
            Auth::Basic { .. } => "Basic Auth",
            Auth::ApiKey { .. } => "API Key",
        }
    }
}

/// Tipo de body, como en Postman.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum BodyMode {
    None,
    #[default]
    Raw,
    UrlEncoded,
    FormData,
}

impl BodyMode {
    pub const ALL: [BodyMode; 4] = [BodyMode::None, BodyMode::Raw, BodyMode::UrlEncoded, BodyMode::FormData];
    pub fn label(self) -> &'static str {
        match self {
            BodyMode::None => "none",
            BodyMode::Raw => "raw",
            BodyMode::UrlEncoded => "x-www-form-urlencoded",
            BodyMode::FormData => "form-data",
        }
    }
}

/// Lenguaje del body raw: decide el Content-Type si no se puso a mano.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum RawType {
    #[default]
    Text,
    Json,
    Xml,
    Html,
    JavaScript,
}

impl RawType {
    pub const ALL: [RawType; 5] = [RawType::Text, RawType::Json, RawType::Xml, RawType::Html, RawType::JavaScript];
    pub fn label(self) -> &'static str {
        match self {
            RawType::Text => "Text",
            RawType::Json => "JSON",
            RawType::Xml => "XML",
            RawType::Html => "HTML",
            RawType::JavaScript => "JavaScript",
        }
    }
    pub fn content_type(self) -> &'static str {
        match self {
            RawType::Text => "text/plain",
            RawType::Json => "application/json",
            RawType::Xml => "application/xml",
            RawType::Html => "text/html",
            RawType::JavaScript => "application/javascript",
        }
    }
    pub fn from_content_type(ct: &str) -> RawType {
        let ct = ct.to_ascii_lowercase();
        if ct.contains("json") {
            RawType::Json
        } else if ct.contains("xml") {
            RawType::Xml
        } else if ct.contains("html") {
            RawType::Html
        } else if ct.contains("javascript") {
            RawType::JavaScript
        } else {
            RawType::Text
        }
    }
}

/// Campo de un body form-data: texto o archivo (ruta en disco).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct FormField {
    pub key: String,
    pub value: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub is_file: bool,
}

impl FormField {
    pub fn is_empty(&self) -> bool {
        self.key.trim().is_empty() && self.value.trim().is_empty()
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Request {
    pub id: u64,
    pub name: String,
    pub method: String,
    pub url: String,
    #[serde(default)]
    pub params: Vec<KeyValue>,
    #[serde(default)]
    pub headers: Vec<KeyValue>,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub auth: Auth,
    #[serde(default)]
    pub body_mode: BodyMode,
    #[serde(default)]
    pub raw_type: RawType,
    #[serde(default)]
    pub urlencoded: Vec<KeyValue>,
    #[serde(default)]
    pub form: Vec<FormField>,
}

impl Request {
    pub fn new(id: u64, name: impl Into<String>) -> Self {
        Self {
            id,
            name: name.into(),
            method: "GET".into(),
            url: String::new(),
            params: vec![],
            headers: vec![],
            body: String::new(),
            auth: Auth::Inherit,
            body_mode: BodyMode::Raw,
            raw_type: RawType::Text,
            urlencoded: vec![],
            form: vec![],
        }
    }

    pub fn from_curl(id: u64, name: impl Into<String>, p: &ParsedCurl) -> Self {
        let mut r = Self::new(id, name);
        r.method = p.method.clone();
        r.url = p.url.clone();
        r.params = params_from_url(&p.url);
        r.headers = p.headers.iter().map(|(k, v)| KeyValue::new(k, v)).collect();
        r.body = p.body.clone();
        r.body_mode = if p.body.is_empty() { BodyMode::None } else { BodyMode::Raw };
        if let Some((_, ct)) = p.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("content-type")) {
            r.raw_type = RawType::from_content_type(ct);
        }
        r
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|h| h.enabled && h.key.trim().eq_ignore_ascii_case(name))
            .map(|h| h.value.as_str())
    }

    /// Copia sin las filas vacías de params/headers (las que deja el editor).
    pub fn cleaned(&self) -> Self {
        let mut r = self.clone();
        r.params.retain(|p| !p.is_empty());
        r.headers.retain(|h| !h.is_empty());
        r.urlencoded.retain(|p| !p.is_empty());
        r.form.retain(|f| !f.is_empty());
        r
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Collection {
    pub id: u64,
    pub name: String,
    #[serde(default)]
    pub requests: Vec<Request>,
    /// Variables de colección ({{nombre}}).
    #[serde(default)]
    pub variables: Vec<KeyValue>,
    /// Auth que heredan los requests con "Heredar de la colección".
    #[serde(default = "no_auth")]
    pub auth: Auth,
}

fn no_auth() -> Auth {
    Auth::None
}

impl Collection {
    pub fn new(id: u64, name: impl Into<String>) -> Self {
        Self { id, name: name.into(), requests: vec![], variables: vec![], auth: Auth::None }
    }
}

/// Entorno: conjunto de variables que se activa desde la barra superior.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Environment {
    pub id: u64,
    pub name: String,
    #[serde(default)]
    pub values: Vec<KeyValue>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Store {
    #[serde(default)]
    next_id: u64,
    #[serde(default)]
    pub collections: Vec<Collection>,
    #[serde(default)]
    pub environments: Vec<Environment>,
    /// Variables globales (valen para todo).
    #[serde(default)]
    pub globals: Vec<KeyValue>,
    #[serde(default)]
    pub active_env: Option<u64>,
}

impl Store {
    pub fn new_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    pub fn collection(&self, id: u64) -> Option<&Collection> {
        self.collections.iter().find(|c| c.id == id)
    }

    pub fn collection_mut(&mut self, id: u64) -> Option<&mut Collection> {
        self.collections.iter_mut().find(|c| c.id == id)
    }

    pub fn request_mut(&mut self, col: u64, req: u64) -> Option<&mut Request> {
        self.collection_mut(col)?.requests.iter_mut().find(|r| r.id == req)
    }

    pub fn request(&self, col: u64, req: u64) -> Option<&Request> {
        self.collection(col)?.requests.iter().find(|r| r.id == req)
    }

    pub fn active_environment(&self) -> Option<&Environment> {
        self.active_env.and_then(|id| self.environments.iter().find(|e| e.id == id))
    }

    pub fn load(path: &Path) -> Result<Store, String> {
        if !path.exists() {
            return Ok(Store::default());
        }
        let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
        let mut store: Store = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        // Asegura que los ids nuevos no choquen con los existentes.
        let max_id = store
            .collections
            .iter()
            .flat_map(|c| std::iter::once(c.id).chain(c.requests.iter().map(|r| r.id)))
            .chain(store.environments.iter().map(|e| e.id))
            .max()
            .unwrap_or(0);
        store.next_id = store.next_id.max(max_id);
        Ok(store)
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        // Escritura atómica: primero a un temporal y luego se renombra.
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, json).map_err(|e| e.to_string())?;
        fs::rename(&tmp, path).map_err(|e| e.to_string())
    }
}

/// Modo portable: los datos viven en la carpeta `datos` junto al ejecutable,
/// así la app se puede llevar en un USB. Si esa carpeta no se puede escribir
/// (p. ej. dentro de Archivos de programa), se usa la carpeta de datos del usuario.
pub fn default_data_path() -> PathBuf {
    let portable = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("datos")))
        .filter(|dir| is_writable(dir));
    portable
        .unwrap_or_else(|| dirs::data_dir().unwrap_or_else(|| PathBuf::from(".")).join("Banconautas"))
        .join("colecciones.json")
}

fn is_writable(dir: &Path) -> bool {
    if fs::create_dir_all(dir).is_err() {
        return false;
    }
    let probe = dir.join(".escritura");
    let ok = fs::write(&probe, b"ok").is_ok();
    let _ = fs::remove_file(&probe);
    ok
}

/// Extrae los parámetros de la query string de una URL.
pub fn params_from_url(url: &str) -> Vec<KeyValue> {
    let Some((_, query)) = url.split_once('?') else {
        return vec![];
    };
    let query = query.split('#').next().unwrap_or("");
    query
        .split('&')
        .filter(|s| !s.is_empty())
        .map(|pair| match pair.split_once('=') {
            Some((k, v)) => KeyValue::new(k, v),
            None => KeyValue::new(pair, ""),
        })
        .collect()
}

/// Reconstruye la URL con los parámetros activos.
pub fn url_with_params(url: &str, params: &[KeyValue]) -> String {
    let base = url.split('?').next().unwrap_or("");
    let query: Vec<String> = params
        .iter()
        .filter(|p| p.enabled && !p.key.is_empty())
        .map(|p| {
            if p.value.is_empty() {
                p.key.clone()
            } else {
                format!("{}={}", p.key, p.value)
            }
        })
        .collect();
    if query.is_empty() {
        base.to_string()
    } else {
        format!("{base}?{}", query.join("&"))
    }
}

/// Nombre sugerido para un request: "GET /users/1" o "GET api.ejemplo.com".
pub fn suggest_name(method: &str, url: &str) -> String {
    let no_scheme = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let no_query = no_scheme.split(['?', '#']).next().unwrap_or("");
    let (host, path) = match no_query.find('/') {
        Some(i) => (&no_query[..i], &no_query[i..]),
        None => (no_query, ""),
    };
    let target = if path.is_empty() || path == "/" { host } else { path };
    format!("{method} {target}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn params_roundtrip() {
        let p = params_from_url("https://x.com/a?page=2&limit=10&flag");
        assert_eq!(p, vec![KeyValue::new("page", "2"), KeyValue::new("limit", "10"), KeyValue::new("flag", "")]);
        assert_eq!(url_with_params("https://x.com/a?old=1", &p), "https://x.com/a?page=2&limit=10&flag");
        assert_eq!(url_with_params("https://x.com/a?old=1", &[]), "https://x.com/a");
    }

    #[test]
    fn suggested_names() {
        assert_eq!(suggest_name("GET", "https://api.x.com/users/1?a=b"), "GET /users/1");
        assert_eq!(suggest_name("POST", "https://api.x.com"), "POST api.x.com");
    }
}
