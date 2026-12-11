// Importar y exportar en el formato público de Postman:
// colecciones v2.0/v2.1 y archivos de entorno.

use crate::model::*;
use serde_json::{Value, json};

pub enum Imported {
    Collection(Collection),
    Environment(Environment),
}

/// Lee un JSON de Postman (colección o entorno). `new_id` da ids nuevos.
pub fn import(text: &str, new_id: &mut dyn FnMut() -> u64) -> Result<Imported, String> {
    let v: Value = serde_json::from_str(text).map_err(|e| format!("No es un JSON válido: {e}"))?;
    if v.get("info").is_some() && v.get("item").is_some() {
        Ok(Imported::Collection(import_collection(&v, new_id)?))
    } else if v.get("values").is_some_and(Value::is_array) {
        Ok(Imported::Environment(Environment {
            id: new_id(),
            name: str_of(&v, "name").unwrap_or("Entorno importado").to_string(),
            values: kv_list(&v["values"]),
        }))
    } else {
        Err("El archivo no parece una colección ni un entorno de Postman (v2.0 / v2.1).".into())
    }
}

fn str_of<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

/// Lista de {key, value, disabled|enabled} → KeyValue.
fn kv_list(v: &Value) -> Vec<KeyValue> {
    v.as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|i| {
                    let key = str_of(i, "key")?;
                    let value = match i.get("value") {
                        Some(Value::String(s)) => s.clone(),
                        Some(Value::Null) | None => String::new(),
                        Some(other) => other.to_string(),
                    };
                    let enabled = !i.get("disabled").and_then(Value::as_bool).unwrap_or(false)
                        && i.get("enabled").and_then(Value::as_bool).unwrap_or(true);
                    Some(KeyValue { key: key.to_string(), value, enabled })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn import_collection(v: &Value, new_id: &mut dyn FnMut() -> u64) -> Result<Collection, String> {
    let name = v["info"].get("name").and_then(Value::as_str).unwrap_or("Colección importada");
    let mut col = Collection::new(new_id(), name);
    col.variables = kv_list(&v["variable"]);
    col.auth = v.get("auth").map(import_auth).unwrap_or(Auth::None);
    walk_items(&v["item"], "", &Auth::Inherit, &mut col.requests, new_id);
    Ok(col)
}

/// Recorre carpetas y requests. Las carpetas se aplanan como "Carpeta / Request".
fn walk_items(items: &Value, prefix: &str, folder_auth: &Auth, out: &mut Vec<Request>, new_id: &mut dyn FnMut() -> u64) {
    let Some(items) = items.as_array() else { return };
    for item in items {
        let name = str_of(item, "name").unwrap_or("Sin nombre");
        let full = if prefix.is_empty() { name.to_string() } else { format!("{prefix} / {name}") };
        if let Some(children) = item.get("item") {
            let auth = item.get("auth").map(import_auth).unwrap_or_else(|| folder_auth.clone());
            walk_items(children, &full, &auth, out, new_id);
        } else if let Some(r) = item.get("request") {
            out.push(import_request(r, full, folder_auth, new_id()));
        }
    }
}

fn import_request(r: &Value, name: String, folder_auth: &Auth, id: u64) -> Request {
    let mut req = Request::new(id, name);
    // "request" puede ser solo una URL en texto.
    if let Some(url) = r.as_str() {
        req.url = url.to_string();
        req.params = params_from_url(&req.url);
        return req;
    }
    req.method = str_of(r, "method").unwrap_or("GET").to_uppercase();
    req.url = match r.get("url") {
        Some(Value::String(s)) => s.clone(),
        Some(u) => str_of(u, "raw").map(str::to_string).unwrap_or_else(|| url_from_parts(u)),
        None => String::new(),
    };
    req.params = params_from_url(&req.url);
    if let Some(Value::Array(q)) = r.get("url").and_then(|u| u.get("query")) {
        // Respeta los params desactivados que Postman guarda aparte.
        let disabled = kv_list(&Value::Array(q.clone())).into_iter().filter(|p| !p.enabled);
        req.params.extend(disabled);
    }
    req.headers = kv_list(&r["header"]);
    req.auth = match r.get("auth") {
        Some(a) => import_auth(a),
        None => folder_auth.clone(),
    };

    let body = &r["body"];
    match str_of(body, "mode") {
        Some("raw") => {
            req.body_mode = BodyMode::Raw;
            req.body = str_of(body, "raw").unwrap_or("").to_string();
            let lang = body.pointer("/options/raw/language").and_then(Value::as_str).unwrap_or("");
            req.raw_type = match lang {
                "json" => RawType::Json,
                "xml" => RawType::Xml,
                "html" => RawType::Html,
                "javascript" => RawType::JavaScript,
                _ => req.header("content-type").map_or(RawType::Text, RawType::from_content_type),
            };
        }
        Some("urlencoded") => {
            req.body_mode = BodyMode::UrlEncoded;
            req.urlencoded = kv_list(&body["urlencoded"]);
        }
        Some("formdata") => {
            req.body_mode = BodyMode::FormData;
            req.form = body["formdata"]
                .as_array()
                .map(|fields| {
                    fields
                        .iter()
                        .filter_map(|f| {
                            let is_file = str_of(f, "type") == Some("file");
                            let value = if is_file {
                                match f.get("src") {
                                    Some(Value::String(s)) => s.clone(),
                                    Some(Value::Array(a)) => a.first().and_then(Value::as_str).unwrap_or("").to_string(),
                                    _ => String::new(),
                                }
                            } else {
                                str_of(f, "value").unwrap_or("").to_string()
                            };
                            Some(FormField {
                                key: str_of(f, "key")?.to_string(),
                                value,
                                enabled: !f.get("disabled").and_then(Value::as_bool).unwrap_or(false),
                                is_file,
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
        }
        _ => req.body_mode = BodyMode::None,
    }
    req
}

fn url_from_parts(u: &Value) -> String {
    let join = |key: &str, sep: &str| {
        u.get(key)
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(sep))
            .unwrap_or_default()
    };
    let protocol = str_of(u, "protocol").map(|p| format!("{p}://")).unwrap_or_default();
    let path = join("path", "/");
    format!("{protocol}{}{}", join("host", "."), if path.is_empty() { String::new() } else { format!("/{path}") })
}

/// Auth de Postman: {"type": "bearer", "bearer": [{"key": "token", "value": "..."}]}
fn import_auth(a: &Value) -> Auth {
    let ty = str_of(a, "type").unwrap_or("noauth");
    let field = |name: &str| -> String {
        let list = &a[ty];
        match list {
            Value::Array(items) => items
                .iter()
                .find(|i| str_of(i, "key") == Some(name))
                .and_then(|i| i.get("value"))
                .map(|v| v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string()))
                .unwrap_or_default(),
            Value::Object(_) => str_of(list, name).unwrap_or("").to_string(),
            _ => String::new(),
        }
    };
    match ty {
        "bearer" => Auth::Bearer { token: field("token") },
        "basic" => Auth::Basic { username: field("username"), password: field("password") },
        "apikey" => Auth::ApiKey { key: field("key"), value: field("value"), in_query: field("in") == "query" },
        "inherit" => Auth::Inherit,
        _ => Auth::None,
    }
}

// ---------- Exportar ----------

fn kv_json(list: &[KeyValue]) -> Value {
    Value::Array(
        list.iter()
            .filter(|kv| !kv.is_empty())
            .map(|kv| {
                let mut o = json!({ "key": kv.key, "value": kv.value });
                if !kv.enabled {
                    o["disabled"] = json!(true);
                }
                o
            })
            .collect(),
    )
}

fn export_auth(a: &Auth) -> Option<Value> {
    let item = |k: &str, v: &str| json!({ "key": k, "value": v, "type": "string" });
    Some(match a {
        Auth::Inherit => return None,
        Auth::None => json!({ "type": "noauth" }),
        Auth::Bearer { token } => json!({ "type": "bearer", "bearer": [item("token", token)] }),
        Auth::Basic { username, password } => {
            json!({ "type": "basic", "basic": [item("username", username), item("password", password)] })
        }
        Auth::ApiKey { key, value, in_query } => json!({
            "type": "apikey",
            "apikey": [item("key", key), item("value", value), item("in", if *in_query { "query" } else { "header" })]
        }),
    })
}

fn export_request(r: &Request) -> Value {
    let mut req = json!({
        "method": r.method,
        "header": kv_json(&r.headers),
        "url": { "raw": r.url, "query": kv_json(&r.params) },
    });
    if let Some(a) = export_auth(&r.auth) {
        req["auth"] = a;
    }
    match r.body_mode {
        BodyMode::None => {}
        BodyMode::Raw if r.body.is_empty() => {}
        BodyMode::Raw => {
            let lang = match r.raw_type {
                RawType::Text => "text",
                RawType::Json => "json",
                RawType::Xml => "xml",
                RawType::Html => "html",
                RawType::JavaScript => "javascript",
            };
            req["body"] = json!({ "mode": "raw", "raw": r.body, "options": { "raw": { "language": lang } } });
        }
        BodyMode::UrlEncoded => req["body"] = json!({ "mode": "urlencoded", "urlencoded": kv_json(&r.urlencoded) }),
        BodyMode::FormData => {
            let fields: Vec<Value> = r
                .form
                .iter()
                .filter(|f| !f.is_empty())
                .map(|f| {
                    let mut o = if f.is_file {
                        json!({ "key": f.key, "type": "file", "src": f.value })
                    } else {
                        json!({ "key": f.key, "value": f.value, "type": "text" })
                    };
                    if !f.enabled {
                        o["disabled"] = json!(true);
                    }
                    o
                })
                .collect();
            req["body"] = json!({ "mode": "formdata", "formdata": fields });
        }
    }
    json!({ "name": r.name, "request": req, "response": [] })
}

/// Colección en formato Postman v2.1 (se puede importar en Postman).
pub fn export_collection(c: &Collection) -> String {
    let mut v = json!({
        "info": {
            "name": c.name,
            "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json",
            "_exporter_id": "banconautas"
        },
        "item": c.requests.iter().map(export_request).collect::<Vec<_>>(),
        "variable": kv_json(&c.variables),
    });
    if let Some(a) = export_auth(&c.auth) {
        v["auth"] = a;
    }
    serde_json::to_string_pretty(&v).unwrap_or_default()
}

/// Entorno en formato Postman.
pub fn export_environment(e: &Environment) -> String {
    let values: Vec<Value> = e
        .values
        .iter()
        .filter(|kv| !kv.is_empty())
        .map(|kv| json!({ "key": kv.key, "value": kv.value, "type": "default", "enabled": kv.enabled }))
        .collect();
    serde_json::to_string_pretty(&json!({ "name": e.name, "values": values, "_postman_variable_scope": "environment" }))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids() -> impl FnMut() -> u64 {
        let mut n = 0;
        move || {
            n += 1;
            n
        }
    }

    const SAMPLE: &str = r#"{
      "info": {"name": "API Demo", "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"},
      "auth": {"type": "bearer", "bearer": [{"key": "token", "value": "{{token}}", "type": "string"}]},
      "variable": [{"key": "base", "value": "https://api.demo.com"}],
      "item": [
        {"name": "Usuarios", "item": [
          {"name": "Listar", "request": {"method": "GET", "header": [{"key": "Accept", "value": "application/json"}],
            "url": {"raw": "{{base}}/users?page=1", "host": ["{{base}}"], "path": ["users"],
                    "query": [{"key": "page", "value": "1"}, {"key": "debug", "value": "true", "disabled": true}]}}},
          {"name": "Crear", "request": {"method": "POST", "header": [],
            "body": {"mode": "raw", "raw": "{\"n\":1}", "options": {"raw": {"language": "json"}}},
            "url": "{{base}}/users"}}
        ]},
        {"name": "Login", "request": {"method": "POST", "auth": {"type": "noauth"},
          "body": {"mode": "urlencoded", "urlencoded": [{"key": "user", "value": "ana"}]},
          "url": {"raw": "{{base}}/login"}}},
        {"name": "Subir", "request": {"method": "POST",
          "body": {"mode": "formdata", "formdata": [{"key": "f", "type": "file", "src": "C:/a.png"}, {"key": "t", "value": "x", "type": "text"}]},
          "url": "{{base}}/upload"}}
      ]
    }"#;

    #[test]
    fn imports_postman_collection() {
        let Imported::Collection(c) = import(SAMPLE, &mut ids()).unwrap() else { panic!("no es colección") };
        assert_eq!(c.name, "API Demo");
        assert_eq!(c.auth, Auth::Bearer { token: "{{token}}".into() });
        assert_eq!(c.variables, vec![KeyValue::new("base", "https://api.demo.com")]);
        let names: Vec<_> = c.requests.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["Usuarios / Listar", "Usuarios / Crear", "Login", "Subir"]);

        let listar = &c.requests[0];
        assert_eq!(listar.url, "{{base}}/users?page=1");
        assert_eq!(listar.params.len(), 2);
        assert!(!listar.params[1].enabled);
        assert_eq!(listar.auth, Auth::Inherit);

        let crear = &c.requests[1];
        assert_eq!((crear.body_mode, crear.raw_type), (BodyMode::Raw, RawType::Json));
        assert_eq!(c.requests[2].auth, Auth::None);
        assert_eq!(c.requests[2].urlencoded, vec![KeyValue::new("user", "ana")]);
        assert!(c.requests[3].form[0].is_file);
        assert_eq!(c.requests[3].form[0].value, "C:/a.png");
    }

    #[test]
    fn export_roundtrip() {
        let Imported::Collection(c) = import(SAMPLE, &mut ids()).unwrap() else { panic!() };
        let text = export_collection(&c);
        assert!(text.contains("collection/v2.1.0"));
        let Imported::Collection(again) = import(&text, &mut ids()).unwrap() else { panic!() };
        assert_eq!(again.requests.len(), 4);
        assert_eq!(again.auth, c.auth);
        assert_eq!(again.requests[1].body, c.requests[1].body);
        assert_eq!(again.requests[3].form, c.requests[3].form);
    }

    #[test]
    fn imports_environment() {
        let text = r#"{"name": "Producción", "values": [{"key": "base", "value": "https://x", "enabled": true}, {"key": "old", "value": "1", "enabled": false}]}"#;
        let Imported::Environment(e) = import(text, &mut ids()).unwrap() else { panic!() };
        assert_eq!(e.name, "Producción");
        assert_eq!(e.values.len(), 2);
        assert!(!e.values[1].enabled);
        let Imported::Environment(back) = import(&export_environment(&e), &mut ids()).unwrap() else { panic!() };
        assert_eq!(back.values, e.values);
    }
}
