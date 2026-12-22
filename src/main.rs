#![cfg_attr(not(test), windows_subsystem = "windows")]
mod core;
mod diagnostics;
mod floating;
mod guard;
mod routing;
mod startup;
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
        .map_err(|_| "程序没能继续工作，请退出后重新打开。".into())
}
#[tauri::command]
async fn open_guide(app: tauri::AppHandle, topic: Option<String>) -> Result<(), String> {
    let section = match topic.as_deref() {
        Some(
            id @ ("settings" | "rules" | "metrics" | "nodes" | "feeds" | "events" | "window"
            | "trouble" | "privacy" | "check"),
        ) => id,
        _ => "start",
    };
    let script = format!("window.guardianTopic = {}; window.dispatchEvent(new CustomEvent('guardian-topic', {{detail: window.guardianTopic}}));", serde_json::json!(section));
    let err = || "打不开使用说明，请重新打开 Guardian，或查看便携包里的使用说明。".to_string();
    if let Some(w) = app.get_webview_window("guide") {
        w.eval(&script).map_err(|_| err())?;
        w.show().map_err(|_| err())?;
        w.unminimize().map_err(|_| err())?;
        return w.set_focus().map_err(|_| err());
    }
    tauri::WebviewWindowBuilder::new(&app, "guide", tauri::WebviewUrl::App("guide.html".into()))
        .title("使用说明 · Codex Network Guardian")
        .initialization_script(script)
        .inner_size(880., 650.)
        .min_inner_size(430., 360.)
        .center()
        .build()
        .map(|_| ())
        .map_err(|_| err())
}
fn main() {
    let args: Vec<_> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--watch") {
        if let Some(pid) = args.get(2).and_then(|p| p.parse().ok()) {
            win::watch(pid)
        }
        return;
    }
    let silent = args.iter().any(|x| x == "--tray");
    let Some(instance) = startup::enter(silent) else {
        return;
    };
    let inbox = instance.inbox.clone();
    let result = tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            status,
            action,
            floating::widget,
            open_guide
        ])
        .setup(move |app| {
            let w = app.get_webview_window("main").unwrap();
            floating::setup(&w)?;
            let menu = MenuBuilder::new(app)
                .text("show", "显示浮窗")
                .text("pause", "暂停 / 继续")
                .text("guide", "使用说明")
                .separator()
                .text("exit", "换回原网络并退出")
                .build()?;
            TrayIconBuilder::new()
                .icon(app.default_window_icon().unwrap().clone())
                .tooltip(concat!(
                    "Codex Network Guardian v",
                    env!("CARGO_PKG_VERSION")
                ))
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "show" => show(app),
                    "guide" => {
                        let app = app.clone();
                        tauri::async_runtime::spawn(async move {
                            if let Err(e) = open_guide(app.clone(), None).await {
                                let _ = app.state::<Bridge>().tx.send(Msg::Notice(e));
                                show(&app)
                            }
                        });
                    }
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
            app.manage(guard::launch(app.handle().clone(), inbox));
            if !silent {
                show(app.handle())
            }
            Ok(())
        })
        .on_window_event(|w, event| {
            if w.label() != "main" {
                return;
            }
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = w.hide();
            }
        })
        .run(tauri::generate_context!());
    if let Err(e) = result {
        startup::error(&format!(
            "没能打开 Guardian 浮窗。请检查 WebView2 是否已安装，并确认便携包已完整解压。\n\n{e}"
        ));
    }
}
