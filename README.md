# Kraiven

App de escritorio local para trabajar con Codex en varios proyectos y cuentas de ChatGPT.

## Desarrollo en macOS

Requiere Node.js 22.12 o posterior, Rust, Git, herramientas de línea de comandos de Xcode y la CLI de Codex. Protocolo verificado con Codex CLI 0.177.4.

```sh
npm ci
npm run tauri dev
```

Para generar la app local:

```sh
npm run tauri build -- --bundles app
```

El bundle queda en `src-tauri/target/release/bundle/macos/Kraiven.app`.

## Uso

1. Añade una carpeta desde **Projects**.
2. En **Accounts**, nombra un perfil y completa el acceso de ChatGPT en el navegador. Crea un perfil por cuenta o espacio de ChatGPT.
3. En **Project settings**, desde el menú de clic derecho del proyecto, puedes guardar la cuenta, el modelo y el razonamiento predeterminados para chats nuevos. En el chat, abre el selector de modelo para cambiar el próximo mensaje.
4. Abre un archivo desde **Files** y pulsa `⌘S` para guardarlo con el editor abierto. Acepta texto UTF-8 de hasta 2 MiB.
5. Revisa cambios preparados, sin preparar y archivos nuevos desde **Changes**. La vista de **Accounts** muestra los límites y fechas de reinicio devueltos por Codex.
6. Abre **Usage** en la barra superior para ver los tokens de las sesiones locales de Kraiven. Filtra por cuenta, proyecto y fechas UTC, o selecciona una barra para ver el detalle de esos días. El desglose incluye agentes, proyectos, cuentas, modelos y fechas.

La sección plegable **Standalone chats** reúne los chats sin proyecto. Comparten la carpeta `standalone/` dentro del directorio de datos de Kraiven. El menú de la sección permite ver sus archivados y abrir la carpeta en Finder.

El chat muestra las actualizaciones de Codex mientras trabaja. Despliega la actividad para leer comandos y resultados, o un archivo de **Changed files** para ver el diff antes de la respuesta final.

Adjunta imágenes PNG, JPEG, GIF o WebP con el clip del chat, pegándolas o arrastrándolas al cuadro de mensaje. Pulsa una imagen del chat para ampliarla. El aro junto a **Send message** muestra la última lectura de contexto reportada por Codex.

En macOS, `⌘W` cierra la pestaña activa del editor o del chat. Arrastra el separador de cada barra lateral para ajustar su ancho. También puedes enfocar el separador y usar las flechas.

El clic derecho abre las opciones de proyectos, chats, archivos y carpetas. Con teclado, enfoca una fila y pulsa `Shift+F10`. Los chats activos se muestran en páginas de 12. Desde **Archived chats** en **Project settings** puedes buscar, abrir y restaurar los chats archivados en una lista paginada.

El selector **Permissions** del chat aplica el modo elegido al siguiente turno. **Ask for approval** te pide las aprobaciones. **Approve for me** las envía al revisor automático de Codex. **Full access** amplía el acceso a archivos y comandos del sistema y requiere confirmación.

Cada perfil tiene una carpeta local de Codex propia. La app enlaza cada conversación a su proyecto y perfil. Ante cambios externos en un archivo abierto, el editor comprueba la versión en disco antes de guardarlo.

## Verificación

```sh
npm run build
cargo test --manifest-path src-tauri/Cargo.toml --locked
```
