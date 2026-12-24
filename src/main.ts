import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";

type State = "idle" | "working" | "done" | "saved";

interface Progress {
  progress: number;
  original_size: number;
  estimated_or_final_size: number | null;
  encoder: string;
  eta_seconds: number | null;
}

interface Compressed {
  original_path: string;
  temp_path: string;
  original_size: number;
  final_size: number;
  modest_saving: boolean;
  encoder: string;
}

interface AppError {
  code: "failed" | "cancelled" | "already_light" | "no_gain";
  message: string;
}

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const toggle = $<HTMLButtonElement>("toggle");
const cancel = $<HTMLButtonElement>("cancel");
const replace = $<HTMLButtonElement>("replace");
const copy = $<HTMLButtonElement>("copy");
const details = $("details");

const SAVED_FEEDBACK_MS = 2100;
/** Un ciclo de salto en styles.css, con margen. */
const HOP_MS = 1500;

let state: State = "idle";
let result: Compressed | null = null;

// ---------------------------------------------------------------- formatos

const percent = new Intl.NumberFormat("es", { style: "percent", maximumFractionDigits: 0 });

function formatSize(bytes: number): string {
  const units = ["B", "kB", "MB", "GB", "TB"];
  let unit = 0;
  while (bytes >= 999.5 && unit < units.length - 1) {
    bytes /= 1000;
    unit++;
  }
  return `${bytes.toLocaleString("es", { maximumSignificantDigits: 3 })} ${units[unit]}`;
}

function formatTime(seconds: number | null): string {
  if (seconds === null) return "Calculando…";
  const s = Math.ceil(seconds);
  return s < 60 ? `${s} s` : `${Math.floor(s / 60)} min ${s % 60} s`;
}

const fileName = (path: string) => path.split(/[\\/]/).pop() ?? path;

/** Un error de Tauri que no venga de nuestros comandos llega como texto. */
function toAppError(error: unknown): AppError {
  return typeof error === "object" && error !== null && "message" in error
    ? (error as AppError)
    : { code: "failed", message: String(error) };
}

// ----------------------------------------------------------------- estados

function show(next: State, title: string, subtitle = "", note = "") {
  state = next;
  document.body.dataset.state = next;
  document.body.classList.remove("dragging");
  document.body.style.removeProperty("--progress");
  $("title").textContent = title;
  $("subtitle").textContent = subtitle;
  $("note").textContent = note;
  $("working").hidden = next !== "working";
  $("choices").hidden = next !== "done";
}

const showIdle = (message = "") => show("idle", "Arrastra un video", message);

function showProgress(p: Progress) {
  if (state !== "working") return;
  // La película bajo la fresa se aplana según el progreso real.
  document.body.style.setProperty("--progress", p.progress.toFixed(4));
  $("percent").textContent = percent.format(p.progress);
  $("meter").ariaValueNow = String(Math.round(p.progress * 100));
  $("d-original").textContent = formatSize(p.original_size);
  $("d-final").textContent = 
    p.estimated_or_final_size === null ? "Calculando…" : formatSize(p.estimated_or_final_size);
  $("d-progress").textContent = percent.format(p.progress);
  $("d-encoder").textContent = p.encoder;
  $("d-eta").textContent = formatTime(p.eta_seconds);
}

/** Espera a que la fresa esté en el punto más alto, para que la caída final
 *  enlace con el salto en curso. */
function topOfHop(): Promise<void> {
  return new Promise((resolve) => {
    const ride = document.querySelector(".ride")!;
    ride.addEventListener("animationiteration", () => resolve(), { once: true });
    setTimeout(resolve, HOP_MS);
  });
}

async function start(inputPath: string) {
  if (state === "working") return;
  if (state === "done") {
    $("subtitle").textContent = "Elige primero qué hacer con este video.";
    return;
  }
  for (const id of ["d-original", "d-final", "d-progress", "d-encoder", "d-eta"]) {
    $(id).textContent = "–";
  }
  $("meter").ariaValueNow = "0";
  $("percent").textContent = percent.format(0);
  cancel.disabled = false;
  show("working", "Comprimiendo…");
  try {
    result = await invoke<Compressed>("compress_video", { inputPath });
    document.body.style.setProperty("--progress", "1");
    $("percent").textContent = percent.format(1);
    await topOfHop();
    // Cancelaron justo cuando terminaba: el temporal ya no existe.
    if (cancel.disabled) return showIdle();
    const saved = 1 - result.final_size / result.original_size;
    show(
      "done",
      `${percent.format(saved)} más ligero`,
      `${formatSize(result.original_size)} → ${formatSize(result.final_size)}`,
      result.modest_saving
        ? "Este video ya estaba bastante optimizado, pero se logró reducir un poco más."
        : "",
    );
  } catch (error) {
    const { code, message } = toAppError(error);
    showIdle(code === "cancelled" ? "" : message);
  }
}

async function finish(command: "replace_original" | "save_copy") {
  if (state !== "done" || !result) return;
  replace.disabled = copy.disabled = true;
  try {
    const placed = await invoke<string>(command, {
      originalPath: result.original_path,
      tempPath: result.temp_path,
    });
    result = null;
    if (command === "replace_original") {
      show("saved", "¡Reemplazado!", "El original está en la papelera.");
    } else {
      show("saved", "¡Copia guardada!", fileName(placed));
    }
    setTimeout(() => state === "saved" && showIdle(), SAVED_FEEDBACK_MS);
  } catch (error) {
    $("subtitle").textContent = toAppError(error).message;
    $("note").textContent = "";
  } finally {
    replace.disabled = copy.disabled = false;
  }
}

// ----------------------------------------------------------------- eventos

toggle.addEventListener("click", () => {
  details.hidden = !details.hidden;
  toggle.textContent = details.hidden ? "Mostrar detalles" : "Ocultar detalles";
  toggle.setAttribute("aria-expanded", String(!details.hidden));
});

cancel.addEventListener("click", () => {
  cancel.disabled = true;
  void invoke("cancel_compression");
});

replace.addEventListener("click", () => finish("replace_original"));
copy.addEventListener("click", () => finish("save_copy"));

// Con dos botones no cabe un "Descartar": Esc tira el resultado sin tocar el original.
window.addEventListener("keydown", async (event) => {
  if (event.key !== "Escape" || state !== "done" || replace.disabled) return;
  result = null;
  await invoke("cancel_compression");
  showIdle();
});

window.addEventListener("contextmenu", (event) => event.preventDefault());

async function openPending() {
  const path = await invoke<string | null>("take_pending_file");
  if (path) await start(path);
}

await getCurrentWebview().onDragDropEvent(({ payload }) => {
  if (payload.type === "drop") {
    document.body.classList.remove("dragging");
    if (payload.paths[0]) void start(payload.paths[0]);
  } else if (payload.type === "enter") {
    document.body.classList.add("dragging");
  } else if (payload.type === "leave") {
    document.body.classList.remove("dragging");
  }
});
await listen<Progress>("compression-progress", ({ payload }) => showProgress(payload));
await listen("file-opened", openPending);
await openPending();
