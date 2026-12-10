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
        }
    }

    pub fn from_curl(id: u64, name: impl Into<String>, p: &ParsedCurl) -> Self {
        Self {
            id,
            name: name.into(),
            method: p.method.clone(),
            url: p.url.clone(),
            params: params_from_url(&p.url),
            headers: p.headers.iter().map(|(k, v)| KeyValue::new(k, v)).collect(),
            body: p.body.clone(),
        }
    }

    /// Copia sin las filas vacías de params/headers (las que deja el editor).
    pub fn cleaned(&self) -> Self {
        let mut r = self.clone();
        r.params.retain(|p| !p.is_empty());
        r.headers.retain(|h| !h.is_empty());
        r
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Collection {
    pub id: u64,
    pub name: String,
    #[serde(default)]
    pub requests: Vec<Request>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Store {
    #[serde(default)]
    next_id: u64,
    #[serde(default)]
    pub collections: Vec<Collection>,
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
