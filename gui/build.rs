//! Bettet unter Windows das App-Icon in die .exe ein.
fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    #[cfg(windows)]
    winresource::WindowsResource::new()
        .set_icon("assets/icon.ico")
        .compile()
        .expect("App-Icon lässt sich nicht einbetten");
}
