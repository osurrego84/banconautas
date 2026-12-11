// Envío de requests HTTP (se ejecuta en un hilo aparte para no congelar la interfaz).

use crate::prepare::{self, Prepared};
use serde::{Deserialize, Serialize};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

/// Tamaño máximo de respuesta que se lee (50 MB).
const MAX_BODY: u64 = 50 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HttpResponse {
    pub status: u16,
    pub reason: String,
    pub headers: Vec<(String, String)>,
    pub body: String,
    /// Tamaño real del body en bytes.
    pub size: usize,
    pub elapsed_ms: u64,
    /// true si el body se recortó al guardarlo en el historial.
    #[serde(default)]
    pub truncated: bool,
}

impl HttpResponse {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

pub type SendResult = Result<HttpResponse, String>;

/// Lanza el envío en segundo plano. `on_done` se llama al terminar (para repintar la UI).
pub fn send_async(req: Prepared, on_done: impl FnOnce() + Send + 'static) -> Receiver<SendResult> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(send(&req));
        on_done();
    });
    rx
}

/// Añade http:// si la URL no trae esquema (como hace Postman).
pub fn normalize_url(url: &str) -> String {
    let url = url.trim();
    if url.contains("://") { url.to_string() } else { format!("http://{url}") }
}

pub fn send(req: &Prepared) -> SendResult {
    let url = req.url.trim();
    if url.is_empty() || url == "http://" {
        return Err("Escribe una URL.".into());
    }

    let mut builder = ureq::http::Request::builder().method(req.method.as_str()).uri(url);
    for (k, v) in &req.headers {
        builder = builder.header(k.as_str(), v.as_str());
    }
    if !req.has_header("user-agent") {
        builder = builder.header("User-Agent", concat!("Banconautas/", env!("CARGO_PKG_VERSION")));
    }
    let (body, content_type) = prepare::body_bytes(&req.body)?;
    if let Some(ct) = content_type.filter(|_| !req.has_header("content-type")) {
        builder = builder.header("Content-Type", ct);
    }
    let request = builder.body(body).map_err(|e| format!("Request no válido: {e}"))?;

    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .allow_non_standard_methods(true)
        .timeout_global(Some(Duration::from_secs(60)))
        .tls_config(TlsConfig::builder().provider(TlsProvider::NativeTls).root_certs(RootCerts::PlatformVerifier).build())
        .build()
        .into();

    let start = Instant::now();
    let mut response = agent.run(request).map_err(describe_error)?;
    let status = response.status();
    let headers = response
        .headers()
        .iter()
        .map(|(k, v)| (k.to_string(), String::from_utf8_lossy(v.as_bytes()).into_owned()))
        .collect();
    let bytes = response.body_mut().with_config().limit(MAX_BODY).read_to_vec().map_err(describe_error)?;
    let elapsed = start.elapsed();

    Ok(HttpResponse {
        status: status.as_u16(),
        reason: status.canonical_reason().unwrap_or("").to_string(),
        headers,
        body: String::from_utf8_lossy(&bytes).into_owned(),
        size: bytes.len(),
        elapsed_ms: elapsed.as_millis() as u64,
        truncated: false,
    })
}

fn describe_error(e: ureq::Error) -> String {
    match e {
        ureq::Error::Timeout(_) => "Se agotó el tiempo de espera (60 s).".into(),
        ureq::Error::HostNotFound => "No se encontró el servidor (revisa la URL o tu conexión).".into(),
        ureq::Error::Io(io) => format!("Error de conexión: {io}"),
        other => format!("Error: {other}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{KeyValue, Request};
    use crate::prepare::{Vars, prepare as prep};

    fn send(req: &Request) -> SendResult {
        super::send(&prep(req, &crate::model::Auth::None, &Vars::default()))
    }

    #[test]
    fn adds_scheme() {
        assert_eq!(normalize_url("localhost:8080/a"), "http://localhost:8080/a");
        assert_eq!(normalize_url("https://x.com"), "https://x.com");
        assert_eq!(format_size(2048), "2.0 KB");
    }

    #[test]
    fn empty_url_is_error() {
        assert!(send(&Request::new(1, "x")).is_err());
    }

    // Requiere Internet: cargo test -- --ignored
    #[test]
    #[ignore]
    fn real_get_and_post() {
        let mut get = Request::new(1, "get");
        get.url = "https://jsonplaceholder.typicode.com/todos/1".into();
        let r = send(&get).unwrap();
        assert_eq!(r.status, 200);
        assert!(r.header("content-type").unwrap().contains("json"));

        let mut post = Request::new(2, "post");
        post.method = "POST".into();
        post.url = "https://jsonplaceholder.typicode.com/posts".into();
        post.headers = vec![KeyValue::new("Content-Type", "application/json")];
        post.body = r#"{"title":"hola"}"#.into();
        post.body_mode = crate::model::BodyMode::Raw;
        let r = send(&post).unwrap();
        assert_eq!(r.status, 201);
        assert!(r.body.contains("hola"));

        // HTML y XML reales: detectar, formatear, resaltar y previsualizar sin errores.
        use crate::format::{self, BodyFormat};
        for (url, expected) in [
            ("https://example.com/", BodyFormat::Html),
            ("https://www.w3schools.com/xml/note.xml", BodyFormat::Xml),
            ("https://en.wikipedia.org/wiki/Rust_(programming_language)", BodyFormat::Html),
        ] {
            let mut req = Request::new(9, "x");
            req.url = url.into();
            let r = send(&req).unwrap();
            let fmt = format::detect(r.header("content-type"), &r.body);
            assert_eq!(fmt, expected, "{url}");
            let pretty = format::pretty(fmt, &r.body).unwrap();
            let job = format::highlight(fmt, &pretty, eframe::egui::FontId::monospace(12.0), format::palette(true));
            assert_eq!(job.text, pretty);
            if fmt == BodyFormat::Html {
                let p = format::html_preview(&r.body);
                assert!(!p.blocks.is_empty(), "{url}");
            }
        }

        let mut missing = Request::new(3, "404");
        missing.url = "https://jsonplaceholder.typicode.com/no-existe".into();
        assert_eq!(send(&missing).unwrap().status, 404);
    }
}

pub fn format_size(bytes: usize) -> String {
    match bytes {
        b if b < 1024 => format!("{b} B"),
        b if b < 1024 * 1024 => format!("{:.1} KB", b as f64 / 1024.0),
        b => format!("{:.1} MB", b as f64 / (1024.0 * 1024.0)),
    }
}
