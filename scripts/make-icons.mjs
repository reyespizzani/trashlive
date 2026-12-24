// Regenera src-tauri/icons a partir de los dos dibujos: app-icon.svg (con cara) y
// app-icon-small.svg (simplificado), que se usa en 50 px o menos.
// `tauri icon` solo admite un dibujo, así que se genera cada juego y se combinan.
import { execFileSync } from "node:child_process";
import { copyFileSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("..", import.meta.url));
const icons = join(root, "src-tauri/icons");
const cli = join(root, "node_modules/@tauri-apps/cli/tauri.js");
const temp = mkdtempSync(join(tmpdir(), "trashlive-icons-"));

const SMALL_PNG = ["32x32.png", "Square30x30Logo.png", "Square44x44Logo.png", "StoreLogo.png"];
const LARGE_PNG = [
  "64x64.png", "128x128.png", "128x128@2x.png", "icon.png",
  "Square71x71Logo.png", "Square89x89Logo.png", "Square107x107Logo.png", "Square142x142Logo.png",
  "Square150x150Logo.png", "Square284x284Logo.png", "Square310x310Logo.png",
];
// 16 px, 16 px@2x y 32 px, con sus máscaras.
const SMALL_ICNS = ["is32", "s8mk", "ic11", "il32", "l8mk"];

function generate(svg) {
  const out = join(temp, svg);
  execFileSync(process.execPath, [cli, "icon", join(root, svg), "-o", out], { stdio: "ignore" });
  return out;
}

function icoLayers(file) {
  const data = readFileSync(file);
  return Array.from({ length: data.readUInt16LE(4) }, (_, i) => {
    const entry = Buffer.from(data.subarray(6 + 16 * i, 22 + 16 * i));
    const offset = entry.readUInt32LE(12);
    return { size: entry[0] || 256, entry, image: data.subarray(offset, offset + entry.readUInt32LE(8)) };
  });
}

function writeIco(file, layers) {
  const header = Buffer.from([0, 0, 1, 0, layers.length, 0]);
  let offset = header.length + 16 * layers.length;
  for (const { entry, image } of layers) {
    entry.writeUInt32LE(offset, 12);
    offset += image.length;
  }
  writeFileSync(file, Buffer.concat([header, ...layers.map((l) => l.entry), ...layers.map((l) => l.image)]));
}

function icnsChunks(file) {
  const data = readFileSync(file);
  const chunks = new Map();
  for (let at = 8; at < data.length; at += data.readUInt32BE(at + 4)) {
    chunks.set(data.toString("latin1", at, at + 4), data.subarray(at, at + data.readUInt32BE(at + 4)));
  }
  return chunks;
}

try {
  const large = generate("app-icon.svg");
  const small = generate("app-icon-small.svg");

  for (const name of LARGE_PNG) copyFileSync(join(large, name), join(icons, name));
  for (const name of SMALL_PNG) copyFileSync(join(small, name), join(icons, name));

  const smallLayers = new Map(icoLayers(join(small, "icon.ico")).map((l) => [l.size, l]));
  // Se conserva el orden de Tauri: usa la primera capa como icono de la ventana.
  const layers = icoLayers(join(large, "icon.ico")).map((l) => (l.size <= 48 ? smallLayers.get(l.size) : l));
  writeIco(join(icons, "icon.ico"), layers);

  const smallChunks = icnsChunks(join(small, "icon.icns"));
  const chunks = [...icnsChunks(join(large, "icon.icns"))].map(([type, chunk]) =>
    SMALL_ICNS.includes(type) ? smallChunks.get(type) : chunk,
  );
  const header = Buffer.from("icns\0\0\0\0", "latin1");
  header.writeUInt32BE(chunks.reduce((sum, c) => sum + c.length, 8), 4);
  writeFileSync(join(icons, "icon.icns"), Buffer.concat([header, ...chunks]));
  console.log(`ICO: ${layers.map((l) => l.size).join(", ")} px · ICNS: ${chunks.length} bloques`);
} finally {
  rmSync(temp, { recursive: true, force: true });
}
