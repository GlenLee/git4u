fn main() {
    // tauri-build embeds icons/icon.ico into the exe but does not watch it.
    println!("cargo:rerun-if-changed=icons");
    tauri_build::build()
}
