# Banconautas

Cliente de APIs de escritorio hecho en Rust (egui/eframe).

## Funciones
- Colecciones: crear, renombrar, eliminar (clic derecho sobre la colección).
- Requests: crear, renombrar, duplicar y eliminar; editar el método, la URL, los Params, los Headers y el Body.
- **Importar cURL** (formatos bash, cmd y PowerShell): `-X`, `-H`, `-d/--data*`, `--json`, `-u`, `-G`, `-I`, `-A`, `-b`, `-F`…
- **Enviar** (botón o `Ctrl+Enter`): la respuesta muestra el estado, el tiempo, el tamaño, el body y los headers.
- **Vistas del body**: **Pretty** (formateado y con colores), **Raw** (tal cual llega) y **Preview** (árbol JSON plegable o vista de texto del HTML, con un botón para abrirlo en el navegador).
- **Formato**: Auto (según el Content-Type o el contenido), JSON, XML, HTML o Text.
- **Historial**: pestaña 🕘 en la barra lateral con los últimos 100 envíos, agrupados por día. Al abrir uno ves su request y su respuesta; desde ahí puedes reenviarlo o guardarlo en una colección (clic derecho). Se guarda en `datos/historial.json`, con los bodies recortados a 256 KB.
- `Ctrl+S` guarda el request.

## Versión portable
`dist/Banconautas/Banconautas.exe` es un único ejecutable que no necesita instalación ni DLLs extra.
Guarda los datos en `datos/colecciones.json`, junto al .exe, así que puedes copiar la carpeta a un USB.
Si esa carpeta no se puede escribir, usa `%APPDATA%\Banconautas`.

## Desarrollo
```powershell
cargo run                 # modo debug
cargo test                # tests (los de red: cargo test -- --include-ignored)
cargo build --release     # genera target/release/Banconautas.exe
```

La carpeta `web/` contiene el prototipo HTML/JS anterior.
