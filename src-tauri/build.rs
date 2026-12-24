fn main() {
    // Tauri does not track the icon files, so without this a new icon would not
    // reach the executable until something else forced a rebuild.
    println!("cargo:rerun-if-changed=icons");
    tauri_build::build()
}
