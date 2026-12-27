fn main() {
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        let icon_path = std::path::Path::new("../../installer/windows/assets/haven.ico");
        if icon_path.exists() {
            res.set_icon(icon_path.to_str().unwrap());
        }
        res.set("ProductName", "Haven");
        res.set("FileDescription", "Haven Background Backup Daemon & System Tray");
        if let Err(err) = res.compile() {
            println!("cargo:warning=Failed to embed Windows icon in havend: {err}");
        }
    }
}
