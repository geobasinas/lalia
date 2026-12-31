fn main() {
    #[cfg(target_os = "windows")]
    {
        println!("cargo:rerun-if-changed=assets/app.ico");
        println!("cargo:rerun-if-changed=assets/tray_recording.ico");

        // Note: gpui_platform already embeds a PerMonitorV2 Windows manifest (type:MANIFEST, id:1),
        // so we only embed our multi-res icons and version metadata here (version comes from pill/Cargo.toml).
        let mut res = winresource::WindowsResource::new();
        res.set_icon_with_id("assets/app.ico", "1");
        res.set_icon_with_id("assets/tray_recording.ico", "2");
        res.set("ProductName", "Lalia");
        res.set("FileDescription", "Lalia — Offline Bilingual English + Greek Dictation");
        res.set("OriginalFilename", "lalia.exe");
        res.compile().expect("failed to compile Windows resources");
    }
}
