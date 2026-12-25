fn main() {
    let mut r = winresource::WindowsResource::new();
    r.set_icon("../app/recursos/icone.ico")
        .set_language(0x0416)
        .set("ProductName", "Transcritor")
        .set("FileDescription", "Transcritor (Compartilhar)")
        .set("LegalCopyright", "")
        .set("OriginalFilename", "Compartilhar.exe");
    r.compile().expect("recursos do Windows");
}
