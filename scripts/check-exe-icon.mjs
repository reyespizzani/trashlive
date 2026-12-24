// Checks that a Windows executable embeds every layer of src-tauri/icons/icon.ico.
// Resources store each layer byte for byte, so it is enough to look for them.
//
//   node scripts/check-exe-icon.mjs <path-to-exe>
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

const exe = readFileSync(process.argv[2]);
const ico = readFileSync(fileURLToPath(new URL("../src-tauri/icons/icon.ico", import.meta.url)));

let missing = 0;
for (let i = 0; i < ico.readUInt16LE(4); i++) {
  const entry = 6 + 16 * i;
  const offset = ico.readUInt32LE(entry + 12);
  const found = exe.includes(ico.subarray(offset, offset + ico.readUInt32LE(entry + 8)));
  console.log(`${ico[entry] || 256} px: ${found ? "ok" : "MISSING"}`);
  if (!found) missing++;
}
if (missing) {
  console.error("The executable does not contain the current icon.");
  process.exit(1);
}
