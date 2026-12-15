# Entrega de funcionalidades

Cada vez que termines una funcionalidad nueva de Kraiven, compila el instalador de macOS desde la raíz de este repositorio.

```sh
npm run tauri build -- --bundles app,dmg
```

Verifica el DMG recién generado en `src-tauri/target/release/bundle/dmg/` con `hdiutil verify`. Incluye en la respuesta final un enlace clicable con la ruta absoluta del archivo `.dmg` generado, listo para abrir.
