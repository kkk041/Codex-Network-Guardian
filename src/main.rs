#![cfg_attr(not(test), windows_subsystem = "windows")]
mod core;
mod floating;
mod guard;
mod sub;
mod win;
use guard::{Bridge, Msg};
use tauri::{
    menu::MenuBuilder,
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    Manager,
};
fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn show(app: &tauri::AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = floating::fit(&w, None);
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}
#[tauri::command]
fn status(state: tauri::State<Bridge>) -> serde_json::Value {
    state.view.lock().unwrap().clone()
}
#[tauri::command]
fn action(state: tauri::State<Bridge>, op: String, a: String, b: String) -> Result<(), String> {
    state
        .tx
        .send(Msg::Action(op, a, b))
        .map_err(|_| "守护线程已停止".into())
}
fn main() {
    let args: Vec<_> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--watch") {
        if let Some(pid) = args.get(2).and_then(|p| p.parse().ok()) {
            win::watch(pid)
        }
        return;
    }
    let Ok(_lock) = win::instance() else {
        let _ = win::save("show", b"1");
        return;
    };
    let silent = args.iter().any(|x| x == "--tray");
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![status, action, floating::widget])
        .setup(move |app| {
            let w = app.get_webview_window("main").unwrap();
            floating::setup(&w)?;
            let menu = MenuBuilder::new(app)
                .text("show", "显示浮窗")
                .text("pause", "暂停 / 恢复守护")
                .separator()
                .text("exit", "恢复代理并退出")
                .build()?;
            TrayIconBuilder::new()
                .icon(app.default_window_icon().unwrap().clone())
                .tooltip("Codex Network Guardian")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "show" => show(app),
                    "pause" => {
                        let _ = app.state::<Bridge>().tx.send(Msg::Action(
                            "pause".into(),
                            String::new(),
                            String::new(),
                        ));
                    }
                    "exit" => {
                        let _ = app.state::<Bridge>().tx.send(Msg::Exit);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if matches!(
                        event,
                        TrayIconEvent::Click {
                            button: MouseButton::Left,
                            button_state: MouseButtonState::Up,
                            ..
                        }
                    ) {
                        show(tray.app_handle())
                    }
                })
                .build(app)?;
            app.manage(guard::launch(app.handle().clone()));
            if !silent {
                show(app.handle())
            }
            Ok(())
        })
        .on_window_event(|w, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = w.hide();
            }
        })
        .run(tauri::generate_context!())
        .expect("桌面环境初始化失败");
}
