// Collection Runner: ejecuta en orden los requests de una colección o carpeta,
// con sus tests, pasando las variables extraídas de un request al siguiente.

use crate::checks::{self, TestResult};
use crate::http;
use crate::model::*;
use crate::prepare::{self, Vars};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct RunResult {
    pub iteration: u32,
    pub name: String,
    pub method: String,
    pub url: String,
    pub status: Option<u16>,
    pub error: Option<String>,
    pub elapsed_ms: u64,
    pub tests: Vec<TestResult>,
}

impl RunResult {
    pub fn passed(&self) -> bool {
        self.error.is_none() && self.tests.iter().all(|t| t.passed)
    }
}

pub enum RunMsg {
    /// Empieza el request n.º `index` (0..total) de la iteración.
    Running { iteration: u32, index: usize, name: String },
    Done(RunResult),
    /// Variable guardada durante la ejecución (para aplicarla también a los datos de la app).
    VarSet { scope: VarScope, name: String, value: String },
    Finished { cancelled: bool },
}

pub struct RunHandle {
    pub rx: Receiver<RunMsg>,
    cancel: Arc<AtomicBool>,
}

impl RunHandle {
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

/// Lanza la ejecución. `store` es una copia: las variables cambian en la copia y se
/// avisan con `RunMsg::VarSet` para que la app las guarde.
pub fn start(
    mut store: Store,
    col: u64,
    folder: Option<String>,
    iterations: u32,
    delay_ms: u64,
    repaint: impl Fn() + Send + 'static,
) -> RunHandle {
    let (tx, rx) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let stop = cancel.clone();
    std::thread::spawn(move || {
        let requests: Vec<Request> = store
            .collection(col)
            .map(|c| c.requests_in(folder.as_deref()).into_iter().cloned().collect())
            .unwrap_or_default();
        let send = |msg| {
            let _ = tx.send(msg);
            repaint();
        };
        let mut cancelled = false;
        'outer: for iteration in 1..=iterations.max(1) {
            for (index, req) in requests.iter().enumerate() {
                if stop.load(Ordering::Relaxed) {
                    cancelled = true;
                    break 'outer;
                }
                send(RunMsg::Running { iteration, index, name: req.name.clone() });
                let collection = store.collection(col);
                let auth = prepare::effective_auth(req, collection).clone();
                let vars = Vars::for_store(&store, Some(col));
                let prepared = prepare::prepare(req, &auth, &vars);
                let url = prepared.url.clone();
                let mut result = RunResult {
                    iteration,
                    name: req.name.clone(),
                    method: req.method.clone(),
                    url,
                    status: None,
                    error: None,
                    elapsed_ms: 0,
                    tests: vec![],
                };
                match http::send(&prepared) {
                    Ok(resp) => {
                        result.status = Some(resp.status);
                        result.elapsed_ms = resp.elapsed_ms;
                        result.tests = checks::run_tests(&req.tests, &resp, &vars);
                        for (scope, name, value) in checks::run_extractions(&req.extract, &resp) {
                            checks::set_var(&mut store, Some(col), scope, &name, &value);
                            send(RunMsg::VarSet { scope, name, value });
                        }
                    }
                    Err(e) => result.error = Some(e),
                }
                send(RunMsg::Done(result));
                if delay_ms > 0 {
                    std::thread::sleep(Duration::from_millis(delay_ms));
                }
            }
        }
        send(RunMsg::Finished { cancelled });
    });
    RunHandle { rx, cancel }
}
