# Especificación

## Producto

Una sola tarea: que un video pese menos sin tener que saber de video. No hay
ajustes, cola ni biblioteca. Un video cada vez y dos salidas posibles.

## Flujo de usuario

1. **Reposo.** Una fresa espera de pie sobre la compresora: respira, parpadea y
   saluda al acercarse. Al arrastrar un archivo se balancea con los brazos en alto.
2. **Comprimiendo.** La fresa salta sobre la compresora y aplasta la película plegada
   que hay debajo, que se hace más fina a medida que avanza. El porcentaje aparece en
   la base. Hay dos acciones discretas: `Mostrar detalles` y `Cancelar`.
3. **Terminado.** La fresa cae en pose de victoria y se ve cuánto adelgazó, con dos
   botones: **Reemplazar** y **Guardar copia**. Tras elegir, un mensaje breve y vuelta
   al reposo.

Los errores aparecen como texto bajo el título, en reposo o junto a los botones si
falla el guardado, para poder reintentar.

### Cómo llega el video

| Vía | Mecanismo |
| --- | --- |
| Soltar en la ventana | `onDragDropEvent` del webview |
| Soltar sobre el `.exe` (Windows) | Argumento de línea de comandos |
| Soltar en el Dock o "Abrir con" (macOS) | `RunEvent::Opened` |

Las dos últimas pueden llegar antes de que cargue la interfaz. Por eso el backend
guarda la ruta y el frontend la recoge con `take_pending_file`, al arrancar y con
cada evento `file-opened`.

Las asociaciones de archivo solo se declaran en `tauri.macos.conf.json`, con rango
`Alternate`: el Dock las necesita y no cambian el reproductor por defecto. En
Windows no se declaran porque el instalador sí se apropiaría de esas extensiones.

Si se sueltan varios archivos se toma el primero. Con un video en marcha o
pendiente de decidir, no se acepta otro.

## Arquitectura

```
Frontend (index.html + src/)          Backend (src-tauri/src/)
  estados idle/working/done/saved       lib.rs     comandos, trabajo actual, cierre
        |  invoke                       ffmpeg.rs  ffprobe, encoder, ffmpeg
        +------------------------->     files.rs   temporales, papelera, mover
        <-------------------------+
           compression-progress
```

### Comandos

| Comando | Qué hace |
| --- | --- |
| `compress_video(input_path)` | Comprime a un temporal y devuelve rutas, tamaños y encoder |
| `replace_original(original_path, temp_path)` | Original a la papelera y el ligero en su lugar |
| `save_copy(original_path, temp_path)` | Guarda `nombre_light.mp4` junto al original |
| `cancel_compression()` | Detiene FFmpeg o descarta el resultado, y borra el temporal |
| `take_pending_file()` | Entrega el video recibido por argumento o por el Dock |

Evento `compression-progress`: `progress` (0 a 1), `original_size`,
`estimated_or_final_size` (nulo hasta tener datos), `encoder` y `eta_seconds`.
`progress` nunca retrocede y se mide en fotogramas, porque el tiempo que informa
FFmpeg puede ser el del audio. Si hay un segundo intento, ocupa el tramo que
faltaba.

Errores: `{ code, message }`, con `code` igual a `failed`, `cancelled`,
`already_light` (ya lo comprimió Trashlive) o `no_gain` (no se ahorra lo suficiente).

## Compresión

### Encoder

| Sistema | Orden |
| --- | --- |
| macOS | `h264_videotoolbox`, `libx264` |
| Windows | `h264_nvenc`, `h264_qsv`, `libx264` |

Que FFmpeg liste un encoder no significa que el equipo tenga ese hardware, así que
la primera vez se codifican unos fotogramas de prueba.

El hardware es más rápido, pero a la misma calidad genera archivos de hasta el doble.
Por eso solo se usa con videos claramente pesados: más de 9 Mb/s a 1080p30, creciendo
con `(píxeles × fps)^0,75`. El resto va directo a `libx264`, que también es la segunda
oportunidad si el hardware falla o no ahorra lo suficiente.

### Calidad

- Calidad constante, sin objetivo ni techo de bitrate: `libx264` con CRF 23 y valores
  parecidos en hardware (`-q:v 65` en VideoToolbox, `-cq 24` en NVENC y
  `-global_quality 24` en QSV).
- La resolución y los fps no cambian. "Reemplazar" no debe quitar resolución sin
  avisar.
- **Entrada:** solo se rechaza sin intentarlo un video que ya comprimió Trashlive. Se
  reconoce porque su pista de video se llama `Trashlive`, y así no se degrada en cada
  pasada.
- **Salida:** depende del ahorro real.

  | Ahorro | Qué ocurre |
  | --- | --- |
  | 10 % o más | Se ofrecen los dos botones |
  | Entre 2 % y 10 % | Igual, con una nota: el video ya estaba bastante optimizado |
  | Menos de 2 % | Se descarta, el original queda intacto y se explica |

- **Corte temprano:** solo se abandona con al menos la mitad procesada y un tamaño
  proyectado del 115 % del original o más. Antes, una intro pesada daría falsos
  positivos.
- Al hardware se le exige el 10 %. Si a mitad no lo proyecta, se cambia a `libx264`,
  que puede conseguir más con el mismo video.

### Qué se conserva

Todas las pistas de audio (AAC ligero se copia, el resto pasa a AAC 160 kb/s), los
subtítulos de texto, los metadatos y la rotación. El MP4 lleva `+faststart`.

### Comprobación

Antes de ofrecer los botones se inspecciona el resultado. Si dura menos que el
original, se descarta y se informa.

## Seguridad de los archivos

- **Orden al reemplazar:** el ligero se mueve primero a la carpeta de destino,
  después el original va a la papelera y por último se renombra. Disco lleno o falta
  de permisos fallan con el original intacto.
- **Nada se sobrescribe:** los destinos se reservan con creación exclusiva. Si el
  nombre está ocupado se prueba `_2`, `_3`…
- **Original modificado:** si cambió desde que empezó la compresión, no se
  reemplaza.
- **Rutas:** el backend solo acepta las del trabajo actual.
- **Cierre:** al salir se detiene FFmpeg y se borra el temporal. Si hay un reemplazo
  en curso, el cierre espera. Los huérfanos de un cierre forzado se borran pasadas
  24 horas.

### Extensión al reemplazar

El resultado siempre es MP4. MP4, M4V y MOV conservan nombre y extensión exactos.
Los demás (MKV, AVI, WebM…) conservan el nombre y pasan a `.mp4`, porque un MP4 con
extensión `.avi` puede no abrirse.

### Papelera en macOS

La crate `trash` usa por defecto el Finder mediante AppleScript, lo que obliga a
pedir permiso de automatización. Se usa su modo `NsFileManager`: la misma papelera
sin ese permiso, aunque el Finder puede no ofrecer "Volver a poner".

## Decisiones de UX

- Cero ajustes técnicos. Los números van detrás de `Mostrar detalles`.
- Sin barra de progreso: el avance es la película que se aplana y un porcentaje
  discreto en la base.
- Exactamente dos botones al final. `Esc` descarta el resultado sin tocar el
  original; cerrar la ventana hace lo mismo.
- Con "Reducir movimiento" activado, la fresa se queda quieta y solo avanzan la
  película y el porcentaje.
- Estilo de póster de esquí Art Déco: colores planos y formas facetadas, sin
  degradados. El volumen sale de combinar planos claros y oscuros. Paleta única en todos
  los sistemas.
- Todo es SVG y CSS, sin imágenes ni filtros. Fresa, plataforma y película comparten
  curvas de animación mientras se tocan, para no separarse ni solaparse.
- La tipografía (Jost) va incluida para que los textos midan lo mismo en Windows y
  macOS.
- El icono tiene dos dibujos: con cara para tamaños grandes y simplificado para 50 px o
  menos, donde los detalles serían ruido.
- macOS siempre muestra una barra de menú, así que se deja un único menú mínimo. En
  Windows no hay ninguno.

## Distribución

- **FFmpeg como sidecar.** Los instaladores llevan `ffmpeg` y `ffprobe` junto al
  ejecutable. La app busca primero ahí y después en el PATH, así que en desarrollo
  basta con tener FFmpeg instalado.
- **Configuración aparte.** `externalBin` está en `tauri.release.conf.json` y no en
  `tauri.conf.json`, porque Tauri no compila si faltan los binarios: `tauri dev` y
  `cargo test` obligarían a descargarlos.
- **Binarios fijados.** `scripts/fetch-ffmpeg.mjs` fija versión y SHA-256, y falla si
  algo no coincide. No se suben al repositorio.
- **CI.** Un tag `v*` prueba y compila en macOS y Windows, y deja un borrador de
  release. Es borrador para no publicar una versión a medias si un sistema falla.
- **Firma.** En macOS la app lleva firma ad-hoc, sin identidad. No evita el aviso de
  Gatekeeper, pero sin ella Apple Silicon daría la app descargada por dañada.
- **Licencia.** Ese FFmpeg es GPL v3. Se ejecuta como proceso aparte y se incluyen la
  licencia y el origen del código.

## Limitaciones actuales

- No hay versión para Mac con Intel ni para Windows en ARM.
- El HDR pasa a 8 bits sin conversión de tono; el HDR10 puede verse apagado.
- Los subtítulos de imagen (PGS, VobSub) se pierden al no caber en MP4.

## Siguientes pasos

- Certificados de firma en Windows, y firma y notarización en macOS.
- `h264_amf` para tarjetas AMD en Windows; hoy usan `libx264`.
