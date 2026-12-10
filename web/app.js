// Posman — réplica básica de Postman: colecciones y requests.
// Los datos se guardan en localStorage del navegador.

const STORAGE_KEY = "posman.collections.v1";
const $ = (sel) => document.querySelector(sel);

const state = {
  collections: load(),
  expanded: new Set(),      // ids de colecciones abiertas en el árbol
  selected: null,           // { colId, reqId }
  draft: null,              // copia editable del request abierto
  dirty: false,
  filter: "",
};

// ---------- Persistencia ----------
function load() {
  try { return JSON.parse(localStorage.getItem(STORAGE_KEY)) || []; }
  catch { return []; }
}
function persist() {
  localStorage.setItem(STORAGE_KEY, JSON.stringify(state.collections));
}

const uid = () => Date.now().toString(36) + Math.random().toString(36).slice(2, 7);
const clone = (o) => JSON.parse(JSON.stringify(o));
const findCol = (id) => state.collections.find((c) => c.id === id);
const findReq = (colId, reqId) => findCol(colId)?.requests.find((r) => r.id === reqId);

function newRequest(name) {
  return { id: uid(), name, method: "GET", url: "", params: [], headers: [], body: "" };
}

// ---------- Modal para pedir nombres ----------
function askName(title, initial = "") {
  return new Promise((resolve) => {
    const modal = $("#modal"), form = $("#modal-form"), input = $("#modal-input");
    $("#modal-title").textContent = title;
    input.value = initial;
    modal.classList.remove("hidden");
    input.focus();
    input.select();
    const close = (value) => {
      modal.classList.add("hidden");
      form.onsubmit = null; $("#modal-cancel").onclick = null; modal.onkeydown = null;
      resolve(value);
    };
    form.onsubmit = (e) => { e.preventDefault(); const v = input.value.trim(); if (v) close(v); };
    $("#modal-cancel").onclick = () => close(null);
    modal.onkeydown = (e) => { if (e.key === "Escape") close(null); };
  });
}

// ---------- Acciones sobre colecciones ----------
async function createCollection() {
  const name = await askName("Nueva colección", "Nueva colección");
  if (!name) return;
  const col = { id: uid(), name, requests: [] };
  state.collections.push(col);
  state.expanded.add(col.id);
  persist();
  renderSidebar();
}

async function renameCollection(colId) {
  const col = findCol(colId);
  const name = await askName("Renombrar colección", col.name);
  if (!name) return;
  col.name = name;
  persist();
  renderSidebar();
  renderEditor();
}

function deleteCollection(colId) {
  const col = findCol(colId);
  if (!confirm(`¿Eliminar la colección "${col.name}" y sus ${col.requests.length} request(s)?`)) return;
  state.collections = state.collections.filter((c) => c.id !== colId);
  if (state.selected?.colId === colId) closeEditor();
  persist();
  renderSidebar();
}

// ---------- Acciones sobre requests ----------
async function addRequest(colId) {
  const name = await askName("Nuevo request", "Nuevo request");
  if (!name) return;
  const req = newRequest(name);
  findCol(colId).requests.push(req);
  state.expanded.add(colId);
  persist();
  openRequest(colId, req.id, true);
}

async function renameRequest(colId, reqId) {
  const req = findReq(colId, reqId);
  const name = await askName("Renombrar request", req.name);
  if (!name) return;
  req.name = name;
  if (state.selected?.reqId === reqId) state.draft.name = name;
  persist();
  renderSidebar();
  renderEditor();
}

function duplicateRequest(colId, reqId) {
  const col = findCol(colId);
  const idx = col.requests.findIndex((r) => r.id === reqId);
  const copy = { ...clone(col.requests[idx]), id: uid(), name: col.requests[idx].name + " (copia)" };
  col.requests.splice(idx + 1, 0, copy);
  persist();
  renderSidebar();
}

function deleteRequest(colId, reqId) {
  const req = findReq(colId, reqId);
  if (!confirm(`¿Eliminar el request "${req.name}"?`)) return;
  const col = findCol(colId);
  col.requests = col.requests.filter((r) => r.id !== reqId);
  if (state.selected?.reqId === reqId) closeEditor();
  persist();
  renderSidebar();
}

function openRequest(colId, reqId, force = false) {
  if (!force && state.dirty && !confirm("Hay cambios sin guardar. ¿Descartarlos?")) return;
  state.selected = { colId, reqId };
  state.draft = clone(findReq(colId, reqId));
  state.dirty = false;
  renderSidebar();
  renderEditor();
}

function closeEditor() {
  state.selected = null;
  state.draft = null;
  state.dirty = false;
  renderEditor();
}

function saveRequest() {
  if (!state.selected) return;
  const col = findCol(state.selected.colId);
  const idx = col.requests.findIndex((r) => r.id === state.selected.reqId);
  state.draft.params = state.draft.params.filter((p) => p.key || p.value);
  state.draft.headers = state.draft.headers.filter((h) => h.key || h.value);
  col.requests[idx] = clone(state.draft);
  state.dirty = false;
  persist();
  renderSidebar();
  renderEditor();
}

function markDirty() {
  state.dirty = true;
  $("#dirty-dot").classList.remove("hidden");
}

// ---------- Render: barra lateral ----------
function el(tag, props = {}, ...children) {
  const node = Object.assign(document.createElement(tag), props);
  node.append(...children.filter((c) => c != null));
  return node;
}

function iconBtn(text, title, onClick) {
  return el("button", {
    className: "icon-btn", textContent: text, title,
    onclick: (e) => { e.stopPropagation(); onClick(); },
  });
}

function renderSidebar() {
  const list = $("#collection-list");
  list.innerHTML = "";
  const f = state.filter.toLowerCase();

  for (const col of state.collections) {
    const colMatch = col.name.toLowerCase().includes(f);
    const reqs = f && !colMatch
      ? col.requests.filter((r) => r.name.toLowerCase().includes(f) || r.url.toLowerCase().includes(f))
      : col.requests;
    if (f && !colMatch && reqs.length === 0) continue;

    const open = state.expanded.has(col.id) || !!f;
    const row = el("div", { className: "row", onclick: () => toggle(col.id) },
      el("span", { className: "caret", textContent: open ? "▼" : "▶" }),
      el("span", { className: "label", textContent: col.name, title: col.name }),
      el("span", { className: "actions" },
        iconBtn("＋", "Añadir request", () => addRequest(col.id)),
        iconBtn("✎", "Renombrar", () => renameCollection(col.id)),
        iconBtn("🗑", "Eliminar", () => deleteCollection(col.id)),
      ),
    );

    const children = el("ul");
    if (open) {
      for (const req of reqs) {
        const selected = state.selected?.reqId === req.id;
        children.append(el("li", {},
          el("div", { className: "row req-row" + (selected ? " selected" : ""), onclick: () => openRequest(col.id, req.id) },
            el("span", { className: `method m-${req.method}`, textContent: req.method === "DELETE" ? "DEL" : req.method }),
            el("span", { className: "label", textContent: req.name, title: req.url || req.name }),
            el("span", { className: "actions" },
              iconBtn("✎", "Renombrar", () => renameRequest(col.id, req.id)),
              iconBtn("⧉", "Duplicar", () => duplicateRequest(col.id, req.id)),
              iconBtn("🗑", "Eliminar", () => deleteRequest(col.id, req.id)),
            ),
          ),
        ));
      }
      if (col.requests.length === 0) {
        children.append(el("li", { className: "empty-col muted" },
          "Colección vacía. ",
          el("a", { href: "#", textContent: "Añadir request", onclick: (e) => { e.preventDefault(); addRequest(col.id); } }),
        ));
      }
    }
    list.append(el("li", {}, row, children));
  }

  $("#empty-sidebar").classList.toggle("hidden", state.collections.length > 0);
}

function toggle(colId) {
  state.expanded.has(colId) ? state.expanded.delete(colId) : state.expanded.add(colId);
  renderSidebar();
}

// ---------- Render: editor ----------
function renderEditor() {
  const has = !!state.draft;
  $("#welcome").classList.toggle("hidden", has);
  $("#editor").classList.toggle("hidden", !has);
  if (!has) return;

  const d = state.draft;
  $("#crumb-collection").textContent = findCol(state.selected.colId).name;
  $("#req-name").value = d.name;
  $("#req-method").value = d.method;
  $("#req-method").className = `method-select m-${d.method}`;
  $("#req-url").value = d.url;
  $("#req-body").value = d.body;
  $("#dirty-dot").classList.toggle("hidden", !state.dirty);
  renderKV("params");
  renderKV("headers");
  renderTabCounts();
}

// Tabla clave/valor editable (siempre deja una fila vacía al final)
function renderKV(kind) {
  const tbody = $(`#${kind}-body`);
  tbody.innerHTML = "";
  const rows = state.draft[kind];
  const all = [...rows, { key: "", value: "", enabled: true, _new: true }];

  all.forEach((item, i) => {
    const onEdit = (field, value) => {
      if (item._new) { delete item._new; rows.push(item); }
      item[field] = value;
      if (kind === "params") syncUrlFromParams();
      markDirty();
      renderTabCounts();
      if (i === all.length - 1) renderKV(kind); // añadir nueva fila vacía
    };
    const input = (field, ph) => {
      const inp = el("input", { type: "text", value: item[field] ?? "", placeholder: ph });
      inp.oninput = () => {
        const pos = inp.selectionStart;
        onEdit(field, inp.value);
        if (i === all.length - 1) { // re-enfocar tras re-render
          const again = tbody.rows[i].querySelectorAll("input[type=text]")[field === "key" ? 0 : 1];
          again.focus(); again.setSelectionRange(pos, pos);
        }
      };
      return inp;
    };
    tbody.append(el("tr", {},
      el("td", {}, item._new ? null : el("input", {
        type: "checkbox", checked: item.enabled !== false,
        onchange: (e) => onEdit("enabled", e.target.checked),
      })),
      el("td", {}, input("key", "Key")),
      el("td", {}, input("value", "Value")),
      el("td", {}, item._new ? null : iconBtn("✕", "Quitar", () => {
        rows.splice(rows.indexOf(item), 1);
        if (kind === "params") syncUrlFromParams();
        markDirty();
        renderKV(kind);
        renderTabCounts();
      })),
    ));
  });
}

function renderTabCounts() {
  for (const kind of ["params", "headers"]) {
    const n = state.draft[kind].filter((r) => r.enabled !== false && r.key).length;
    const tab = document.querySelector(`.tab[data-tab="${kind}"]`);
    tab.innerHTML = kind[0].toUpperCase() + kind.slice(1) + (n ? ` <span class="count">(${n})</span>` : "");
  }
}

// ---------- Sincronización URL <-> Params ----------
function syncUrlFromParams() {
  const base = state.draft.url.split("?")[0];
  const qs = state.draft.params
    .filter((p) => p.enabled !== false && p.key)
    .map((p) => `${p.key}=${p.value ?? ""}`)
    .join("&");
  state.draft.url = qs ? `${base}?${qs}` : base;
  $("#req-url").value = state.draft.url;
}

function syncParamsFromUrl() {
  const [, qs = ""] = state.draft.url.split(/\?(.*)/s);
  const disabled = state.draft.params.filter((p) => p.enabled === false);
  const fromUrl = qs ? qs.split("&").filter(Boolean).map((pair) => {
    const [key, ...rest] = pair.split("=");
    return { key, value: rest.join("="), enabled: true };
  }) : [];
  state.draft.params = [...fromUrl, ...disabled];
  renderKV("params");
  renderTabCounts();
}

// ---------- Eventos ----------
$("#btn-new-collection").onclick = createCollection;
$("#btn-welcome-new").onclick = createCollection;
$("#btn-save").onclick = saveRequest;
$("#search").oninput = (e) => { state.filter = e.target.value; renderSidebar(); };

$("#req-name").oninput = (e) => { state.draft.name = e.target.value; markDirty(); };
$("#req-method").onchange = (e) => {
  state.draft.method = e.target.value;
  e.target.className = `method-select m-${e.target.value}`;
  markDirty();
};
$("#req-url").oninput = (e) => { state.draft.url = e.target.value; syncParamsFromUrl(); markDirty(); };
$("#req-body").oninput = (e) => { state.draft.body = e.target.value; markDirty(); };

document.querySelectorAll(".tab").forEach((tab) => {
  tab.onclick = () => {
    document.querySelectorAll(".tab").forEach((t) => t.classList.toggle("active", t === tab));
    document.querySelectorAll(".tab-panel").forEach((p) =>
      p.classList.toggle("hidden", p.dataset.panel !== tab.dataset.tab));
  };
});

document.addEventListener("keydown", (e) => {
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "s") {
    e.preventDefault();
    saveRequest();
  }
});

window.addEventListener("beforeunload", (e) => {
  if (state.dirty) { e.preventDefault(); e.returnValue = ""; }
});

// Abrir todas las colecciones al cargar
state.collections.forEach((c) => state.expanded.add(c.id));
renderSidebar();
renderEditor();
