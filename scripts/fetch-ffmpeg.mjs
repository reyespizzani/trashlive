// Descarga ffmpeg y ffprobe estáticos a src-tauri/binaries/ con el nombre que
// exige Tauri para los sidecars: <nombre>-<target-triple>[.exe]
//
//   npm run ffmpeg:fetch                      (para esta máquina)
//   npm run ffmpeg:fetch -- <target-triple>
//
// Las versiones y los SHA-256 están fijados. Para actualizar FFmpeg hay que
// cambiar ambos aquí y la versión en src-tauri/licenses/FFMPEG.txt.

import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { chmodSync, copyFileSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const RIEDL = "https://ffmpeg.martin-riedl.de/download/macos/arm64/1795207104_9.1";
const GYAN = "https://github.com/GyanD/codexffmpeg/releases/download/9.1";

/** Cada archivo comprimido, y qué ruta interna corresponde a cada programa. */
const SOURCES = {
  "aarch64-apple-darwin": [
    {
      url: `${RIEDL}/ffmpeg.zip`,
      sha256: "1f66e9a690a7f1c9e60b012379f8869c11818d1797f45b21dbb2f2564ba61ae1",
      files: { ffmpeg: "ffmpeg" },
    },
    {
      url: `${RIEDL}/ffprobe.zip`,
      sha256: "6ef2df5f575042923a28537ab37adf936f28bf3e7b85de23a1447ed447ec1dbd",
      files: { ffprobe: "ffprobe" },
    },
  ],
  "x86_64-pc-windows-msvc": [
    {
      url: `${GYAN}/ffmpeg-9.1-essentials_build.zip`,
      sha256: "b9bbbb3acece000cbeec994f856649354e52c773807841e78908374b24d658fd",
      files: {
        ffmpeg: "ffmpeg-9.1-essentials_build/bin/ffmpeg.exe",
        ffprobe: "ffmpeg-9.1-essentials_build/bin/ffprobe.exe",
      },
    },
  ],
};

const hostTriple = () => /host: (\S+)/.exec(execFileSync("rustc", ["-vV"], { encoding: "utf8" }))[1];

const target = process.argv[2] ?? hostTriple();
const sources = SOURCES[target];
if (!sources) {
  console.error(`No hay FFmpeg configurado para ${target}. Disponibles: ${Object.keys(SOURCES).join(", ")}`);
  process.exit(1);
}

// bsdtar abre .zip y viene de serie en macOS y Windows. En Windows se usa la ruta
// completa porque Git Bash antepone GNU tar, que no sabe hacerlo.
const tar =
  process.platform === "win32" ? join(process.env.SystemRoot, "System32", "tar.exe") : "/usr/bin/tar";
const extension = target.includes("windows") ? ".exe" : "";
const binaries = fileURLToPath(new URL("../src-tauri/binaries/", import.meta.url));
const work = mkdtempSync(join(tmpdir(), "trashlive-ffmpeg-"));

try {
  mkdirSync(binaries, { recursive: true });
  for (const { url, sha256, files } of sources) {
    console.log(`Descargando ${url}`);
    const response = await fetch(url);
    if (!response.ok) throw new Error(`${url} respondió ${response.status}`);
    const data = Buffer.from(await response.arrayBuffer());
    const actual = createHash("sha256").update(data).digest("hex");
    if (actual !== sha256) {
      throw new Error(`El SHA-256 de ${url} no coincide.\n  esperado ${sha256}\n  recibido ${actual}`);
    }
    const archive = join(work, "archivo.zip");
    writeFileSync(archive, data);
    for (const [name, inner] of Object.entries(files)) {
      execFileSync(tar, ["-xf", archive, "-C", work, inner]);
      const output = join(binaries, `${name}-${target}${extension}`);
      copyFileSync(join(work, inner), output);
      chmodSync(output, 0o755);
      console.log(`  → ${output}`);
    }
  }
} finally {
  rmSync(work, { recursive: true, force: true });
}
