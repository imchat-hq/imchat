fn main() {
    // 远程加载的员工端页面调用自定义命令需要显式 ACL 权限：
    // 为下列命令自动生成 allow-<command> / deny-<command>，并在 capabilities 中引用。
    tauri_build::try_build(
        tauri_build::Attributes::new().app_manifest(tauri_build::AppManifest::new().commands(&[
            "get_server_state",
            "set_server_urls",
            "set_session",
            "clear_session",
            "capture_screen",
            "open_meeting_window",
            "close_meeting_window",
        ])),
    )
    .expect("failed to run tauri-build");
}
