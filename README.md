# Trashlive

Compactador de videos de escritorio para macOS y Windows. Arrastras un video
pesado, la app lo aplasta y eliges: **Reemplazar** (el original va a la papelera)
o **Guardar copia**.

## Descarga e instalación

Los instaladores están en **[Releases](https://github.com/reyespizzani/trashlive/releases)**.
No hace falta instalar nada más: FFmpeg ya viene incluido.

| Sistema | Archivo |
| --- | --- |
| Windows 10 y 11 (x64) | `Trashlive_…_x64-setup.exe` |
| macOS 12 o posterior (Apple Silicon) | `Trashlive_…_aarch64.dmg` |

En Windows también hay un `.msi`, pensado para instalaciones administradas. Todavía
no hay versión para Mac con procesador Intel.

### La primera vez, el sistema te avisará

Los instaladores aún no están firmados con un certificado comercial, así que Windows
y macOS no pueden comprobar quién los publica. Descárgalos solo desde el enlace de
arriba.

- **Windows:** si aparece SmartScreen, pulsa *Más información → Ejecutar de todas
  formas*.
- **macOS 14 o anterior:** arrastra Trashlive a Aplicaciones, haz clic derecho sobre
  ella y elige *Abrir*.
- **macOS 15 o posterior:** el clic derecho ya no basta. Intenta abrirla una vez y ve
  a *Ajustes del Sistema → Privacidad y seguridad → Abrir igualmente*.

Solo hay que hacerlo una vez por versión.

---

Hecho con Tauri v2 (Rust), TypeScript sin frameworks y FFmpeg. El diseño y las
decisiones están en [SPECS.md](SPECS.md).

## Requisitos para desarrollar

- [Node.js](https://nodejs.org) 22 o posterior
- [Rust](https://rustup.rs) estable
- `ffmpeg` y `ffprobe` en el PATH (solo para desarrollar; los instaladores los incluyen)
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

## Compilar los instaladores en local

Primero se descarga el FFmpeg que irá dentro (versión y SHA-256 fijados en el script):

```bash
npm run ffmpeg:fetch
```

```bash
npm run release:build
```

Cada sistema genera los suyos: `.dmg` en macOS, `.exe` y `.msi` en Windows.

## Publicar una versión

1. Sube el número de versión en `src-tauri/tauri.conf.json`, `src-tauri/Cargo.toml` y
   `package.json`, y haz commit.
2. Crea y sube el tag con ese mismo número, por ejemplo `v0.1.0`.
3. GitHub Actions pasa las pruebas, compila en macOS y Windows y deja los instaladores
   en un **borrador** de release.
4. Pruébalos y pulsa *Publish release*.

Para compilar sin crear una release: *Actions → Release → Run workflow*. Los
instaladores quedan como artefactos de esa ejecución.

## Estructura

| Ruta | Contenido |
| --- | --- |
| `index.html`, `src/` | Interfaz: escena SVG, estilos y los estados |
| `src-tauri/src/lib.rs` | Ventana, comandos, recepción de archivos y limpieza |
| `src-tauri/src/ffmpeg.rs` | Inspección, elección de encoder, compresión y progreso |
| `src-tauri/src/files.rs` | Temporales, papelera, reemplazo y copia |
| `src-tauri/tests/flow.rs` | Pruebas de integración con FFmpeg |
| `src-tauri/tauri.release.conf.json` | Lo que solo se aplica a los instaladores: FFmpeg, licencias y firma |
| `scripts/fetch-ffmpeg.mjs` | Descarga FFmpeg para incluirlo en la app |
| `.github/workflows/release.yml` | Compilación y publicación |
| `app-icon.svg`, `app-icon-small.svg` | Iconos fuente, para tamaños grandes y pequeños (`npm run icons` regenera el resto) |

## Licencias de terceros

Los instaladores incluyen `ffmpeg` y `ffprobe`, distribuidos bajo la GPL v3. Los
detalles y el origen del código están en
[src-tauri/licenses/FFMPEG.txt](src-tauri/licenses/FFMPEG.txt).

La tipografía es [Jost](https://github.com/indestructible-type/Jost), con licencia
[SIL OFL 1.1](src-tauri/licenses/JOST-OFL.txt).
