//! Icon and version shown by Windows.
fn main() {
    println!("cargo:rerun-if-changed=assets/fares.ico");
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/fares.ico").set("ProductName", "Fares").set("FileDescription", "Fares");
        res.compile().expect("cannot add the icon");
    }
}
