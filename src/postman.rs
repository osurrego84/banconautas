// Importar y exportar en el formato público de Postman:
// colecciones v2.0/v2.1 y archivos de entorno.

use crate::model::*;
use serde_json::{Value, json};

const BANCONAUTAS_TAG: &str = "// banconautas: ";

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
    let mut folders = vec![];
    walk_items(&v["item"], "", &Auth::Inherit, &mut col.requests, &mut folders, new_id);
    col.folders = folders;
    Ok(col)
}

/// Recorre carpetas y requests. Las carpetas de Postman pasan a ser carpetas de Banconautas.
fn walk_items(
    items: &Value,
    folder: &str,
    folder_auth: &Auth,
    out: &mut Vec<Request>,
    folders: &mut Vec<String>,
    new_id: &mut dyn FnMut() -> u64,
) {
    let Some(items) = items.as_array() else { return };
    for item in items {
        let name = str_of(item, "name").unwrap_or("Sin nombre");
        if let Some(children) = item.get("item") {
            // "/" separa subcarpetas: si el nombre lo trae, se cambia.
            let clean = name.replace('/', "-");
            let path = if folder.is_empty() { clean } else { format!("{folder}/{clean}") };
            folders.push(path.clone());
            let auth = item.get("auth").map(import_auth).unwrap_or_else(|| folder_auth.clone());
            walk_items(children, &path, &auth, out, folders, new_id);
        } else if let Some(r) = item.get("request") {
            let mut req = import_request(r, name.to_string(), folder_auth, new_id());
            req.folder = folder.to_string();
            let (tests, extract) = import_tests(item);
            req.tests = tests;
            req.extract = extract;
            out.push(req);
        }
    }
}

/// Convierte las líneas más comunes de los scripts de tests de Postman en reglas:
/// `pm.response.to.have.status(200)` y `pm.environment.set("x", pm.response.json().a.b)`.
fn import_tests(item: &Value) -> (Vec<TestRule>, Vec<Extraction>) {
    let mut tests = vec![];
    let mut extract = vec![];
    let Some(events) = item.get("event").and_then(Value::as_array) else { return (tests, extract) };
    for ev in events.iter().filter(|e| str_of(e, "listen") == Some("test")) {
        let lines: Vec<String> = match ev.pointer("/script/exec") {
            Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(str::to_string).collect(),
            Some(Value::String(s)) => s.lines().map(str::to_string).collect(),
            _ => vec![],
        };
        // Exportado por Banconautas: trae las reglas exactas.
        if let Some(data) = lines.iter().find_map(|l| l.trim().strip_prefix(BANCONAUTAS_TAG)) {
            if let Ok(v) = serde_json::from_str::<Value>(data) {
                let tests = serde_json::from_value(v["tests"].clone()).unwrap_or_default();
                let extract = serde_json::from_value(v["extract"].clone()).unwrap_or_default();
                return (tests, extract);
            }
        }
        // Variables tipo `var jsonData = pm.response.json();`
        let json_vars: Vec<String> = lines
            .iter()
            .filter(|l| l.contains("pm.response.json()") && l.contains('='))
            .filter_map(|l| {
                let left = l.split('=').next()?.trim();
                left.split_whitespace().last().map(str::to_string)
            })
            .collect();
        for line in &lines {
            let line = line.trim();
            if let Some(code) = between(line, "pm.response.to.have.status(", ")") {
                if code.trim().parse::<u16>().is_ok() {
                    tests.push(TestRule { expected: code.trim().to_string(), ..Default::default() });
                }
            }
            for (setter, scope) in [
                ("pm.environment.set(", VarScope::Environment),
                ("pm.collectionVariables.set(", VarScope::Collection),
                ("pm.globals.set(", VarScope::Global),
            ] {
                let Some(args) = between(line, setter, ");") else { continue };
                let Some((name, expr)) = args.split_once(',') else { continue };
                let name = name.trim().trim_matches(|c| c == '"' || c == '\'' || c == '`');
                let expr = expr.trim();
                let path = expr
                    .strip_prefix("pm.response.json()")
                    .or_else(|| json_vars.iter().find_map(|v| expr.strip_prefix(v.as_str())));
                let header = between(expr, "pm.response.headers.get(", ")");
                let (source, path) = match (path, header) {
                    (Some(p), _) => (TestTarget::Json, p.trim_start_matches('.').to_string()),
                    (None, Some(h)) => (TestTarget::Header, h.trim_matches(|c| c == '"' || c == '\'').to_string()),
                    _ => continue,
                };
                extract.push(Extraction { enabled: true, variable: name.to_string(), source, path, scope });
            }
        }
    }
    (tests, extract)
}

fn between<'a>(s: &'a str, start: &str, end: &str) -> Option<&'a str> {
    let i = s.find(start)? + start.len();
    let rest = &s[i..];
    Some(&rest[..rest.rfind(end)?])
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
    let mut item = json!({ "name": r.name, "request": req, "response": [] });
    let script = export_tests(r);
    if !script.is_empty() {
        item["event"] = json!([{ "listen": "test", "script": { "type": "text/javascript", "exec": script } }]);
    }
    item
}

/// Ruta JSON → expresión JavaScript: `data.items[0].id` → `.data.items[0].id`
fn js_path(path: &str) -> String {
    let p = path.trim().trim_start_matches('$').trim_start_matches('.');
    if p.is_empty() { String::new() } else { format!(".{p}") }
}

fn js_str(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_default()
}

/// Reglas y extracciones como script de tests de Postman.
fn export_tests(r: &Request) -> Vec<String> {
    let mut lines = vec![];
    if !r.tests.is_empty() || !r.extract.is_empty() {
        // Copia exacta de las reglas, para que al volver a importar en Banconautas no se pierda nada.
        let data = json!({ "tests": r.tests, "extract": r.extract });
        lines.push(format!("{BANCONAUTAS_TAG}{data}"));
    }
    for t in r.tests.iter().filter(|t| t.enabled) {
        let actual = match t.target {
            TestTarget::Status => "pm.response.code".to_string(),
            TestTarget::Time => "pm.response.responseTime".to_string(),
            TestTarget::Header => format!("pm.response.headers.get({})", js_str(t.path.trim())),
            TestTarget::Body => "pm.response.text()".to_string(),
            TestTarget::Json => format!("pm.response.json(){}", js_path(&t.path)),
        };
        let numeric = matches!(t.target, TestTarget::Status | TestTarget::Time) || t.expected.trim().parse::<f64>().is_ok();
        let expected = if numeric && !t.expected.trim().is_empty() { t.expected.trim().to_string() } else { js_str(&t.expected) };
        let check = match t.op {
            TestOp::Equals if numeric => format!("pm.expect(Number({actual})).to.eql({expected});"),
            TestOp::Equals => format!("pm.expect({actual}).to.eql({expected});"),
            TestOp::NotEquals => format!("pm.expect({actual}).to.not.eql({expected});"),
            TestOp::Contains => format!("pm.expect(String({actual})).to.include({});", js_str(&t.expected)),
            TestOp::NotContains => format!("pm.expect(String({actual})).to.not.include({});", js_str(&t.expected)),
            TestOp::Greater => format!("pm.expect(Number({actual})).to.be.above({expected});"),
            TestOp::Less => format!("pm.expect(Number({actual})).to.be.below({expected});"),
            TestOp::Exists => format!("pm.expect({actual}).to.not.be.undefined;"),
            TestOp::NotExists => format!("pm.expect({actual}).to.be.undefined;"),
        };
        lines.push(format!("pm.test({}, function () {{ {check} }});", js_str(&crate::checks::rule_name(t))));
    }
    for e in r.extract.iter().filter(|e| e.enabled && !e.variable.trim().is_empty()) {
        let value = match e.source {
            TestTarget::Status => "pm.response.code".to_string(),
            TestTarget::Time => "pm.response.responseTime".to_string(),
            TestTarget::Header => format!("pm.response.headers.get({})", js_str(e.path.trim())),
            TestTarget::Body => "pm.response.text()".to_string(),
            TestTarget::Json => format!("pm.response.json(){}", js_path(&e.path)),
        };
        let setter = match e.scope {
            VarScope::Environment => "pm.environment.set",
            VarScope::Collection => "pm.collectionVariables.set",
            VarScope::Global => "pm.globals.set",
        };
        lines.push(format!("{setter}({}, {value});", js_str(e.variable.trim())));
    }
    lines
}

/// Árbol de items de una carpeta: primero sus subcarpetas y luego sus requests.
fn export_folder(c: &Collection, folder: &str, all: &[String]) -> Vec<Value> {
    let mut items: Vec<Value> = Collection::subfolders(folder, all)
        .into_iter()
        .map(|sub| json!({ "name": folder_name(sub), "item": export_folder(c, sub, all) }))
        .collect();
    items.extend(c.requests.iter().filter(|r| normalize_folder(&r.folder) == folder).map(export_request));
    items
}

/// Colección en formato Postman v2.1 (se puede importar en Postman).
pub fn export_collection(c: &Collection) -> String {
    let all = c.all_folders();
    let mut v = json!({
        "info": {
            "name": c.name,
            "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json",
            "_exporter_id": "banconautas"
        },
        "item": export_folder(c, "", &all),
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
        {"name": "Login",
          "event": [{"listen": "test", "script": {"exec": [
            "pm.test(\"Status code is 200\", function () {",
            "    pm.response.to.have.status(200);",
            "});",
            "var jsonData = pm.response.json();",
            "pm.environment.set(\"token\", jsonData.data.token);"
          ]}}],
          "request": {"method": "POST", "auth": {"type": "noauth"},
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
        let names: Vec<_> = c.requests.iter().map(|r| (r.folder.as_str(), r.name.as_str())).collect();
        assert_eq!(names, [("Usuarios", "Listar"), ("Usuarios", "Crear"), ("", "Login"), ("", "Subir")]);
        assert_eq!(c.folders, vec!["Usuarios".to_string()]);
        // Tests del script de Postman convertidos en reglas.
        assert_eq!(c.requests[2].tests, vec![TestRule { expected: "200".into(), ..Default::default() }]);
        assert_eq!(
            c.requests[2].extract,
            vec![Extraction { variable: "token".into(), path: "data.token".into(), ..Default::default() }]
        );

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
        assert_eq!(again.requests[0].folder, "Usuarios");
        assert_eq!(again.requests[2].tests, c.requests[2].tests);
        assert_eq!(again.requests[2].extract, c.requests[2].extract);
        assert!(text.contains("pm.response.json().data.token"));
    }

    #[test]
    fn exports_nested_folders_in_order() {
        let mut c = Collection::new(1, "c");
        let req = |id, folder: &str, name: &str| {
            let mut r = Request::new(id, name);
            r.folder = folder.into();
            r
        };
        c.requests = vec![req(2, "", "raiz"), req(3, "A/B", "profundo"), req(4, "A", "en A")];
        c.folders = vec!["Vacia".into()];
        let names: Vec<_> = c.requests_in(None).iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["profundo", "en A", "raiz"]);
        assert_eq!(c.requests_in(Some("A")).len(), 2);
        let v: Value = serde_json::from_str(&export_collection(&c)).unwrap();
        assert_eq!(v["item"][0]["name"], "A");
        assert_eq!(v["item"][0]["item"][0]["name"], "B");
        assert_eq!(v["item"][0]["item"][0]["item"][0]["name"], "profundo");
        assert_eq!(v["item"][1]["name"], "Vacia");
        assert_eq!(v["item"][2]["name"], "raiz");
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
