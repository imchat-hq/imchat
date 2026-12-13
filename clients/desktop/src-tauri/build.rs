fn main() {
    // 远程加载的员工端页面调用自定义命令需要显式 ACL 权限：
    // 为下列命令自动生成 allow-<command> / deny-<command>，并在 capabilities 中引用。
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(
        tauri_build::AppManifest::new().commands(&[
            "get_server_state",
            "probe_server",
            "set_server_urls",
            "set_session",
            "clear_session",
            "capture_screen",
            "open_meeting_window",
            "close_meeting_window",
            "window_minimize",
            "window_toggle_maximize",
            "window_close",
            "window_start_drag",
            "window_move_by",
            "window_set_auth_mode",
            "show_todo_sticky",
            "get_todo_sticky",
            "close_todo_sticky",
            "open_todo_page",
            "download_url",
            "download_status",
            "download_pause",
            "download_cancel",
            "open_file",
            "reveal_file",
            "locate_local_file",
            "set_main_fullscreen",
            "open_shot_overlay",
            "show_shot_window",
            "get_shot_payload",
            "get_shot_conv",
            "get_shot_token",
            "finish_shot",
            "cancel_shot",
            "take_shot_result",
        ]),
    ))
    .expect("failed to run tauri-build");
}
