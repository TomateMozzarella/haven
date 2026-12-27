fn main() {
    #[cfg(windows)]
    {
        let manifest_dir = std::path::PathBuf::from(
            std::env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| ".".into()),
        );
        let icon_path = manifest_dir.join("../../installer/windows/assets/haven.ico");
        println!("cargo:rerun-if-changed={}", icon_path.display());

        let mut res = winresource::WindowsResource::new();
        if icon_path.exists() {
            res.set_icon(icon_path.to_str().unwrap());
        }
        res.set("ProductName", "Haven");
        res.set("FileDescription", "Haven - Background Daemon");
        res.set("CompanyName", "TomateMozzarella");
        if let Err(err) = res.compile() {
            println!("cargo:warning=Failed to embed Windows icon in havend: {err}");
        }
    }
}
