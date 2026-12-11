# Banconautas

Cliente de APIs de escritorio hecho en Rust (egui/eframe).

## Funciones
- Colecciones: crear, renombrar, eliminar (clic derecho sobre la colección).
- Requests: crear, renombrar, duplicar y eliminar; editar el método, la URL, los Params, la Auth, los Headers y el Body.
- **Entornos y variables**: `{{variable}}` en URL, params, headers, body y auth. Variables globales, de colección y de entorno (gana la más concreta) y dinámicas: `{{$guid}}`, `{{$timestamp}}`, `{{$isoTimestamp}}`, `{{$randomInt}}`. El entorno activo se elige arriba a la derecha (**⚙ Entornos** para editarlos).
- **Autenticación**: Bearer Token, Basic Auth y API Key (en header o query), por request o heredada de la colección.
- **Tipos de body**: none, raw (Text, JSON, XML, HTML, JavaScript; pone el Content-Type), x-www-form-urlencoded y form-data con archivos.
- **Postman**: importa colecciones v2.0/v2.1 (las carpetas se aplanan como «Carpeta / Request») y entornos; exporta colecciones (clic derecho → Exportar) y entornos en formato Postman.
- **Generar código** (botón **</> Código**): cURL, Python (requests), JavaScript (fetch) y PowerShell.
- **Importar cURL** (formatos bash, cmd y PowerShell): `-X`, `-H`, `-d/--data*`, `--json`, `-u`, `-G`, `-I`, `-A`, `-b`, `-F`…
- **Enviar** (botón o `Ctrl+Enter`): la respuesta muestra el estado, el tiempo, el tamaño, el body y los headers.
- **Vistas del body**: **Pretty** (formateado y con colores), **Raw** (tal cual llega) y **Preview** (árbol JSON plegable o vista de texto del HTML, con un botón para abrirlo en el navegador).
- **Formato**: Auto (según el Content-Type o el contenido), JSON, XML, HTML o Text.
- **Respuesta**: pestañas Body, Headers y Cookies; copiar o guardar la respuesta en un archivo.
- **Tema** claro u oscuro (botón arriba a la derecha).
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
