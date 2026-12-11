# Banconautas

Cliente de APIs de escritorio hecho en Rust (egui/eframe).

## Funciones
- Colecciones: crear, renombrar, eliminar (clic derecho sobre la colección).
- Requests: crear, renombrar, duplicar, mover y eliminar; editar el método, la URL, los Params, la Auth, los Headers, el Body y los Tests.
- **Carpetas y subcarpetas** dentro de las colecciones (clic derecho → Nueva carpeta / Mover a carpeta…).
- **Pestañas**: varios requests abiertos a la vez (`Ctrl+W` o clic central para cerrar).
- **Tests** sobre la respuesta: status, tiempo, headers, body o campos JSON (`data.items[0].id`) con «es igual a», «contiene», «mayor/menor que», «existe»…; el resultado sale en la pestaña Tests de la respuesta.
- **Guardar en variables** datos de la respuesta (p. ej. el token del login) en el entorno, la colección o las globales.
- **Collection Runner**: ejecuta una colección o carpeta en orden, con iteraciones y espera entre requests, y muestra qué pasó y qué falló.
- **Entornos y variables**: `{{variable}}` en URL, params, headers, body y auth. Variables globales, de colección y de entorno (gana la más concreta) y dinámicas: `{{$guid}}`, `{{$timestamp}}`, `{{$isoTimestamp}}`, `{{$randomInt}}`. El entorno activo se elige arriba a la derecha (**⚙ Entornos** para editarlos).
- **Autenticación**: Bearer Token, Basic Auth y API Key (en header o query), por request o heredada de la colección.
- **Tipos de body**: none, raw (Text, JSON, XML, HTML, JavaScript; pone el Content-Type), x-www-form-urlencoded y form-data con archivos.
- **Postman**: importa colecciones v2.0/v2.1 (con sus carpetas y los tests más comunes: `pm.response.to.have.status`, `pm.environment.set(..., pm.response.json()...)`) y entornos; exporta colecciones (clic derecho → Exportar, con los tests como script de Postman) y entornos.
- **Generar código** (botón **</> Código**): cURL, Python (requests), JavaScript (fetch) y PowerShell.
- **Importar cURL** (formatos bash, cmd y PowerShell): `-X`, `-H`, `-d/--data*`, `--json`, `-u`, `-G`, `-I`, `-A`, `-b`, `-F`…
- **Enviar** (botón o `Ctrl+Enter`): la respuesta muestra el estado, el tiempo, el tamaño, el body y los headers.
- **Vistas del body**: **Pretty** (formateado y con colores), **Raw** (tal cual llega) y **Preview** (árbol JSON plegable o vista de texto del HTML, con un botón para abrirlo en el navegador). Los JSON/XML grandes (hasta 20 MB) también se colorean sin perder fluidez.
- **Respuestas binarias**: las imágenes (PNG, JPEG, GIF, WebP, BMP, ICO) se muestran como imagen; PDF, zip y demás se pueden guardar como archivo.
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
