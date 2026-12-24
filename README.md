# Trashlive

Compactador de videos de escritorio para macOS y Windows. Arrastras un video
pesado, la app lo aplasta y eliges: **Reemplazar** (el original va a la papelera)
o **Guardar copia**.

Hecho con Tauri v2 (Rust), TypeScript sin frameworks y FFmpeg. El diseño y las
decisiones están en [SPECS.md](SPECS.md).

## Requisitos

- [Node.js](https://nodejs.org) 22 o posterior
- [Rust](https://rustup.rs) estable
- `ffmpeg` y `ffprobe` en el PATH (más adelante irán dentro de la app)
- macOS: Xcode Command Line Tools (`xcode-select --install`)
- Windows: Microsoft C++ Build Tools y WebView2 (ya viene con Windows 11)

Para instalar FFmpeg en macOS:

```bash
brew install ffmpeg
```

Y en Windows:

```bash
winget install Gyan.FFmpeg
```

## Desarrollo

```bash
npm install
```

```bash
npm run tauri dev
```

Para abrir la app directamente con un video, como si lo soltaras sobre el `.exe`:

```bash
npm run tauri dev -- -- -- /ruta/al/video.mov
```

Soltar un video **sobre el icono del Dock** solo funciona con la app empaquetada,
porque macOS lee los tipos de archivo admitidos del `Info.plist` del `.app`:

```bash
npm run tauri build -- --debug --bundles app
```

El resultado queda en `src-tauri/target/debug/bundle/macos/Trashlive.app`.

## Pruebas

```bash
cargo test --manifest-path src-tauri/Cargo.toml
```

Generan sus propios videos con FFmpeg y no usan la papelera real.

## Compilar para distribuir

```bash
npm run tauri build
```

Hay que ejecutarlo en cada sistema: el `.app`/`.dmg` en macOS y el instalador en
Windows. Los binarios salen sin firmar.

## Estructura

| Ruta | Contenido |
| --- | --- |
| `index.html`, `src/` | Interfaz: escena SVG, estilos y los estados |
| `src-tauri/src/lib.rs` | Ventana, comandos, recepción de archivos y limpieza |
| `src-tauri/src/ffmpeg.rs` | Inspección, elección de encoder, compresión y progreso |
| `src-tauri/src/files.rs` | Temporales, papelera, reemplazo y copia |
| `src-tauri/tests/flow.rs` | Pruebas de integración con FFmpeg |
| `app-icon.svg` | Icono fuente (`npx tauri icon app-icon.svg` regenera el resto) |
