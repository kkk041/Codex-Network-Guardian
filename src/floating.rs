use crate::win;
use serde::{Deserialize, Serialize};
use tauri::{PhysicalPosition, PhysicalSize, WebviewWindow};

const PANEL: (u32, u32) = (324, 250);
const PILL: (u32, u32) = (244, 56);

#[derive(Serialize, Deserialize)]
pub struct Layout {
    compact: bool,
    top: bool,
    x: i32,
    y: i32,
}

fn clamp_axis(origin: i32, length: u32, size: u32, pos: i32) -> i32 {
    pos.clamp(
        origin,
        origin.saturating_add(length.saturating_sub(size) as i32),
    )
}

fn state(w: &WebviewWindow) -> tauri::Result<Layout> {
    let p = w.outer_position()?;
    Ok(Layout {
        compact: w.inner_size()?.to_logical::<f64>(w.scale_factor()?).height < 120.,
        top: w.is_always_on_top()?,
        x: p.x,
        y: p.y,
    })
}

// Keep the nearer corner anchored when expanding, including on secondary displays.
pub fn fit(w: &WebviewWindow, compact: Option<bool>) -> tauri::Result<()> {
    let Some(m) = w.current_monitor()?.or(w.primary_monitor()?) else {
        return Ok(());
    };
    let a = m.work_area();
    let old = w.outer_size()?;
    let p = w.outer_position()?;
    let (width, height) = if compact.unwrap_or(state(w)?.compact) {
        PILL
    } else {
        PANEL
    };
    let size = PhysicalSize::new(
        ((width as f64 * m.scale_factor()).round() as u32).min(a.size.width),
        ((height as f64 * m.scale_factor()).round() as u32).min(a.size.height),
    );
    let axis = |pos: i32, prev: u32, next: u32, origin: i32, length: u32| {
        let far = pos - origin + prev as i32 / 2 > length as i32 / 2;
        let dest = if far {
            pos + prev as i32 - next as i32
        } else {
            pos
        };
        clamp_axis(origin, length, next, dest)
    };
    let dst = PhysicalPosition::new(
        axis(p.x, old.width, size.width, a.position.x, a.size.width),
        axis(p.y, old.height, size.height, a.position.y, a.size.height),
    );
    if size != old {
        w.set_size(size)?;
    }
    if dst != p {
        w.set_position(dst)?;
    }
    Ok(())
}

pub fn setup(w: &WebviewWindow) -> tauri::Result<()> {
    let saved = std::fs::read(win::root().join("window.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<Layout>(&b).ok());
    let compact = saved.as_ref().is_some_and(|s| s.compact);
    if let Some(ref s) = saved {
        w.set_always_on_top(s.top)?;
    }
    if let Some(m) = w.primary_monitor()? {
        let a = m.work_area();
        let (width, height) = if compact { PILL } else { PANEL };
        let monitors = w.available_monitors()?;
        let target = saved.as_ref().and_then(|s| {
            monitors.iter().find(|m| {
                let a = m.work_area();
                (a.position.x..a.position.x + a.size.width as i32).contains(&s.x)
                    && (a.position.y..a.position.y + a.size.height as i32).contains(&s.y)
            })
        });
        let scale = target.unwrap_or(&m).scale_factor();
        let pixels = |n: u32| (n as f64 * scale).round() as u32;
        let p = if let (Some(s), Some(_)) = (saved, target) {
            PhysicalPosition::new(s.x, s.y)
        } else {
            PhysicalPosition::new(
                a.position.x + a.size.width as i32 - pixels(width + 22) as i32,
                a.position.y + pixels(32) as i32,
            )
        };
        w.set_size(PhysicalSize::new(pixels(width), pixels(height)))?;
        w.set_position(p)?;
    }
    fit(w, Some(compact))
}

#[tauri::command]
pub fn widget(window: WebviewWindow, op: String) -> Result<Layout, String> {
    let exec = || -> tauri::Result<Layout> {
        match op.as_str() {
            "drag" => window.start_dragging()?,
            "hide" => window.hide()?,
            "top" => window.set_always_on_top(!window.is_always_on_top()?)?,
            "fold" | "expand" => fit(&window, Some(op == "fold"))?,
            "settle" => fit(&window, None)?,
            _ => (),
        }
        state(&window)
    };
    let out = exec().map_err(|_| "浮窗操作失败，请从托盘重新打开")?;
    if matches!(op.as_str(), "fold" | "expand" | "settle" | "hide" | "top") {
        win::save("window.json", &serde_json::to_vec(&out).unwrap())?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn edges_and_secondary_monitor() {
        assert_eq!(clamp_axis(-1920, 1920, 455, -50), -455);
        assert_eq!(clamp_axis(36, 1260, 455, -200), 36);
        assert_eq!(clamp_axis(0, 500, 585, 20), 0);
    }
}
