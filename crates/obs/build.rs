//! macOS link flags for the plugin.
fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        // libobs's symbols resolve in OBS at load (flat namespace): no OBS to build against, none to run the tests
        println!("cargo:rustc-link-arg=-Wl,-undefined,dynamic_lookup");
        // cargo's cdylib gets its absolute build path as its install name
        println!("cargo:rustc-cdylib-link-arg=-Wl,-install_name,@rpath/x5desk-obs");
    }
}
