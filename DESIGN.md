---
name: Kraiven
description: "Espacio de trabajo de escritorio en inglés para Codex."
colors:
  canvas: "#17201f"
  rail: "#111918"
  panel: "#151e1d"
  chrome: "#121b19"
  control: "#202b29"
  hover: "#283633"
  selected: "#233832"
  line: "#2b3a36"
  line-strong: "#3c504a"
  line-input: "#6b8278"
  text: "#e0e8e4"
  muted: "#9baa9f"
  accent: "#a4dec6"
  accent-strong: "#b7ebd7"
  accent-ink: "#122a22"
  warn: "#e5bf89"
  error: "#f0ad9f"
  composer: "#1c2825"
  count: "#2b4139"
  approval: "#2a2720"
typography:
  title:
    fontSize: "28px"
    fontWeight: 640
    lineHeight: 1.14
    letterSpacing: "-.035em"
  body:
    fontFamily: '-apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif'
    fontSize: "13px"
    fontWeight: 400
  label:
    fontSize: "12px"
    fontWeight: 630
  button:
    fontSize: "13px"
    fontWeight: 620
  code:
    fontFamily: '"SFMono-Regular", Consolas, "Liberation Mono", monospace'
    fontSize: "13px"
    lineHeight: 1.65
  count:
    fontFamily: '"SFMono-Regular", Consolas, "Liberation Mono", monospace'
    fontSize: "10px"
  metadata:
    fontFamily: '"SFMono-Regular", Consolas, "Liberation Mono", monospace'
    fontSize: "11px"
rounded:
  count: "4px"
  row: "6px"
  button: "7px"
  card: "8px"
  message: "10px"
  composer: "12px"
spacing:
  icon-gap: "7px"
  row-inset: "8px"
  composer-inset: "10px"
  section-gap: "12px"
  conversation-gutter: "24px"
components:
  button-primary:
    backgroundColor: "{colors.accent}"
    textColor: "{colors.accent-ink}"
    typography: "{typography.button}"
    rounded: "{rounded.button}"
    padding: "0 10px"
    height: "34px"
  button-primary-hover:
    backgroundColor: "{colors.accent-strong}"
  button-secondary:
    backgroundColor: "{colors.control}"
    textColor: "{colors.text}"
    typography: "{typography.button}"
    rounded: "{rounded.button}"
    padding: "0 10px"
    height: "34px"
  button-secondary-hover:
    backgroundColor: "{colors.hover}"
  button-text:
    backgroundColor: "transparent"
    textColor: "{colors.accent}"
    typography: "{typography.body}"
    rounded: "{rounded.row}"
    padding: "0 7px"
    height: "30px"
  input-text:
    backgroundColor: "{colors.control}"
    textColor: "{colors.text}"
    typography: "{typography.body}"
    rounded: "{rounded.row}"
    padding: "5px 7px"
    height: "30px"
  inspector-tabs:
    backgroundColor: "{colors.panel}"
    textColor: "{colors.muted}"
    typography: "{typography.body}"
    padding: "0 8px"
    height: "42px"
  tab-current:
    textColor: "{colors.accent}"
  project-row-selected:
    backgroundColor: "{colors.selected}"
    textColor: "{colors.accent}"
    rounded: "{rounded.row}"
    padding: "4px 8px"
    height: "32px"
  change-count:
    backgroundColor: "{colors.count}"
    textColor: "{colors.accent}"
    typography: "{typography.count}"
    rounded: "{rounded.count}"
    padding: "2px 4px"
  approval-card:
    backgroundColor: "{colors.approval}"
    textColor: "{colors.text}"
    rounded: "{rounded.card}"
    padding: "12px"
  composer:
    backgroundColor: "{colors.composer}"
    textColor: "{colors.text}"
    typography: "{typography.body}"
    rounded: "{rounded.composer}"
    padding: "10px"
---

# Interfaz de Kraiven

## Overview

**Creative North Star: "Mesa de trabajo en carbón y menta"**

El carbón verdoso distingue las zonas de trabajo. La menta señala dónde actuar y qué está seleccionado. Los controles compactos dejan sitio para leer conversaciones, editar archivos y revisar cambios.

**Key Characteristics**

- Paneles definidos por tono y bordes finos.
- Controles y mensajes en inglés.
- Rutas, código, diffs y cifras de cuota en monoespaciada.

## Colors

La menta marca acciones principales, selección, foco y cuota. Las filas seleccionadas combinan texto menta y un fondo verde más profundo. El fondo de trabajo, la barra de proyectos y el inspector usan tres tonos de carbón verdoso. El texto secundario se reserva para contexto y metadatos.

El ámbar identifica aprobaciones y cambios sin guardar. El salmón identifica errores y bajas. Los diffs conservan el prefijo de cada línea junto al color.

## Typography

La tipografía del sistema sirve a controles y mensajes. El título de vista aparece en bienvenida y ajustes. Las etiquetas de formulario usan un peso ligeramente superior al del texto. El editor usa monoespaciada con interlineado amplio. Diffs, cuotas y estado del editor usan monoespaciada compacta.

## Layout

La ventana combina una columna de proyectos, un área central para conversación o edición y un inspector de archivos y cambios. Proyectos e inspector pueden ocultarse. La barra inferior identifica la rama, los cambios y la cuenta activa.

La barra superior mide 51 px y la inferior, 27 px. Proyectos e inspector miden 236 y 310 px. A 1120 px o menos pasan a 205 y 260 px. A 940 px o menos, el inspector cubre parte del área central cuando Proyectos está visible. A 820 px o menos, Proyectos se convierte en panel superpuesto. A partir de 620 px hacia abajo, el inspector se superpone incluso con Proyectos oculto.

La conversación y su compositor comparten un ancho máximo de 806 px. Cuentas y ajustes limitan su contenido a 740 px. A 620 px o menos se reducen los márgenes interiores.

En macOS, los controles nativos de ventana comparten la barra superior con la marca y la navegación. Los espacios libres de la barra permiten arrastrar la ventana. Su tamaño se restaura al abrir Kraiven.

## Elevation & Depth

Los paneles fijos se distinguen mediante tono y divisores de un píxel. Los paneles superpuestos usan una sombra suave hacia el área de trabajo.

## Shapes

Las filas y campos comparten un redondeo discreto. El compositor y los mensajes del usuario usan esquinas más amplias. El signo K, dibujado para Kraiven, usa el mismo motivo en la interfaz y en los iconos PNG e ICNS. Los iconos de controles son de Lucide.

## Components

- **Botones.** La acción principal usa fondo menta y texto oscuro. Las acciones secundarias usan carbón y borde. Los botones de texto usan menta sobre fondo transparente.
- **Campos.** Fondo de control, borde visible y texto secundario para el ejemplo. El borde cambia a menta al pasar el puntero. El foco de teclado se muestra con un contorno menta de 2 px con 3 px de separación. Los selectores de formularios y filtros usan la misma flecha y borde. En el chat, los selectores muestran texto y flecha sobre fondo transparente. El selector de modelo abre un menú con búsqueda, selección y ajustes disponibles.
- **Navegación.** Las filas seleccionadas usan un fondo verde y las pestañas activas se subrayan en menta. El contador de cambios cabe dentro de su pestaña.
- **Aprobaciones.** Una tarjeta ámbar tenue en el chat identifica la acción y reúne las opciones de respuesta.
- **Cambios.** El diff usa fondos distintos para altas y bajas. El prefijo de línea conserva la distinción al leer o copiar.
- **Cuotas.** La barra y el porcentaje comparten el acento menta. El texto indica el periodo medido y cuándo se reinicia.

## Do's and Don'ts

- Usa menta en la acción principal, la selección y el foco de teclado.
- Conserva los prefijos de línea al mostrar un diff.
- Identifica la acción solicitada antes de ofrecer los controles de aprobación.

## Uso

**Usage** amplía el área central para consultar el historial. Los filtros preceden a una fila de totales, un gráfico temporal y una tabla de detalle. Las barras responden a foco y selección. La tabla permite consultar las cifras por agente, proyecto, cuenta, modelo o fecha.
