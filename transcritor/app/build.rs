fn main() {
    // Ausentes nas edicoes "N" do Windows: carregadas so no primeiro uso (ver audio.rs).
    for dll in ["mfplat.dll", "mfreadwrite.dll"] {
        println!("cargo:rustc-link-arg-bins=/DELAYLOAD:{dll}");
    }
    println!("cargo:rustc-link-arg-bins=delayimp.lib");
    let c = slint_build::CompilerConfiguration::new().with_style("fluent".into());
    slint_build::compile_with_config("ui/app.slint", c).expect("interface");
    let mut r = winresource::WindowsResource::new();
    r.set_icon("recursos/icone.ico")
        .set_language(0x0416)
        .set("ProductName", "Transcritor")
        .set("FileDescription", "Transcritor")
        .set("LegalCopyright", "")
        .set("OriginalFilename", "Transcritor.exe")
        .set_manifest(include_str!("recursos/manifesto.xml"));
    r.compile().expect("recursos do Windows");
}
