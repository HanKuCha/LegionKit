fn main() {
    println!("cargo:rerun-if-changed=assets/app.manifest");
    println!("cargo:rerun-if-changed=assets/icon.ico");

    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/icon.ico");
    res.set_manifest_file("assets/app.manifest");
    res.set("ProductName", "LegionKit");
    res.set("FileDescription", "LegionKit — Ultra-lightweight Native Rust Toolkit for Lenovo Legion");
    res.set("CompanyName", "HanKuCha");
    res.compile().expect("Failed to compile Windows resources");
}
