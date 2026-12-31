// Windows 下不弹黑色控制台窗口
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod api;
mod app;
mod generator;
mod netutil;
mod plate_number;
mod saved;
mod state;

use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui;
use tracing::{error, info};
use tracing_subscriber::EnvFilter;

use crate::app::PlateStudioApp;
use crate::generator::PlateGenerator;
use crate::state::AppState;

fn resolve_assets_dir() -> PathBuf {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()));
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(dir) = &exe_dir {
        candidates.push(dir.join("assets"));
    }
    candidates.push(PathBuf::from("assets"));
    // 开发态：target/<profile>/../../assets 即仓库根目录的 assets
    if let Some(root) = exe_dir.as_ref().and_then(|d| d.parent()).and_then(|d| d.parent()) {
        candidates.push(root.join("assets"));
    }

    for c in candidates {
        if c.join("plate_model").is_dir() && c.join("font_model").is_dir() {
            return c;
        }
    }
    exe_dir
        .map(|d| d.join("assets"))
        .unwrap_or_else(|| PathBuf::from("assets"))
}

fn resolve_output_dir() -> PathBuf {
    let candidates = [
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("output"))),
        Some(PathBuf::from("output")),
    ];
    for c in candidates.into_iter().flatten() {
        if std::fs::create_dir_all(&c).is_ok() {
            return c;
        }
    }
    PathBuf::from("output")
}

fn resolve_data_dir() -> PathBuf {
    let candidates = [
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("data"))),
        Some(PathBuf::from("data")),
    ];
    for c in candidates.into_iter().flatten() {
        if std::fs::create_dir_all(&c).is_ok() {
            return c;
        }
    }
    PathBuf::from("data")
}

/// 启动失败时：写日志 + Windows 弹窗。release 无控制台，否则双击后毫无反应。
fn fatal(message: impl std::fmt::Display) -> ! {
    let text = message.to_string();
    eprintln!("{text}");
    let log_path = write_error_log(&text);
    #[cfg(windows)]
    {
        let mut dialog = text.clone();
        if let Some(p) = &log_path {
            dialog.push_str(&format!("\n\n错误日志：{}", p.display()));
        }
        show_error_dialog(&dialog);
    }
    #[cfg(not(windows))]
    {
        if let Some(p) = &log_path {
            eprintln!("错误日志：{}", p.display());
        }
    }
    std::process::exit(1);
}

fn write_error_log(text: &str) -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
    {
        candidates.push(dir.join("plate-studio-error.log"));
    }
    candidates.push(std::env::temp_dir().join("plate-studio-error.log"));
    candidates
        .into_iter()
        .find(|p| std::fs::write(p, text).is_ok())
}

#[cfg(windows)]
fn show_error_dialog(text: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};

    let to_wide = |s: &str| -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    };
    let body = to_wide(text);
    let title = to_wide("Plate Studio 启动失败");
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            body.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct CliArgs {
    pub api_only: bool,
    pub port: Option<u16>,
}

pub(crate) fn parse_args_from(args: impl IntoIterator<Item = String>) -> Result<CliArgs, String> {
    let mut api_only = false;
    let mut port = None;
    let mut iter = args.into_iter().skip(1);

    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--api-only" => api_only = true,
            "--port" | "-p" => {
                if let Some(val) = iter.next() {
                    match val.parse::<u16>() {
                        Ok(p) if p > 0 => port = Some(p),
                        _ => return Err(format!("端口号必须是 1..=65535 的整数，收到: {val}")),
                    }
                } else {
                    return Err("--port / -p 后面必须提供端口号".into());
                }
            }
            _ => {}
        }
    }

    Ok(CliArgs { api_only, port })
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env().add_directive("info".parse().unwrap()))
        .init();

    if let Err(e) = run() {
        fatal(format!("运行失败：{e}"));
    }
}

fn run() -> eframe::Result<()> {
    let args = match parse_args_from(std::env::args()) {
        Ok(a) => a,
        Err(e) => fatal(format!("参数错误：{e}")),
    };

    let assets_dir = resolve_assets_dir();
    let output_dir = resolve_output_dir();
    let data_dir = resolve_data_dir();
    info!("assets: {}", assets_dir.display());
    info!("output: {}", output_dir.display());
    info!("data: {}", data_dir.display());
    let keep = api::output_keep_limit();
    if keep > 0 {
        let removed = api::prune_old_outputs(&output_dir, keep);
        if removed > 0 {
            info!("已清理 {removed} 个旧输出图（保留最近 {keep} 张）");
        }
    }

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let handle = rt.handle().clone();

    // 绑定端口（未显式指定时自动从 DEFAULT_PORT 递增顺延）
    let (listener, port) = match rt.block_on(api::bind_listener(args.port)) {
        Ok(v) => v,
        Err(e) => fatal(format!("{e:#}")),
    };

    let state = AppState::new(assets_dir.clone(), output_dir.clone(), port);
    let generator = match PlateGenerator::new(&assets_dir) {
        Ok(g) => Arc::new(g),
        Err(e) => fatal(format!(
            "加载素材失败：{e:#}\n请确认 assets 目录与 exe 同级（发行包已包含），或从包含 assets 的目录启动。"
        )),
    };

    let api_state = state.clone();
    let api_gen = generator.clone();

    if args.api_only {
        info!("API-only mode on 0.0.0.0:{port} (LAN enabled)");
        for u in netutil::lan_base_urls(port) {
            info!("LAN URL: {u}");
        }
        // 前台运行，避免 spawn + 后台进程被 SIGHUP 杀掉
        if let Err(e) = rt.block_on(api::start_api_server(api_state.clone(), api_gen, listener, port)) {
            error!("API server failed: {e:#}");
            fatal(format!("API 服务启动失败：{e:#}"));
        }
        return Ok(());
    }

    rt.spawn(async move {
        if let Err(e) = api::start_api_server(api_state.clone(), api_gen, listener, port).await {
            error!("API server failed: {e:#}");
            let mut data = api_state.inner.write().await;
            data.api_listening = false;
            data.api_error = Some(e.to_string());
            data.log(format!("API 启动失败: {e}"));
        }
    });

    std::thread::spawn(move || {
        rt.block_on(async {
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(3600)).await;
            }
        });
    });

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1100.0, 720.0])
            .with_min_inner_size([800.0, 560.0])
            .with_title(format!("Plate Studio — 车牌生成 (:{port})")),
        ..Default::default()
    };

    eframe::run_native(
        "Plate Studio",
        native_options,
        Box::new(move |cc| {
            Ok(Box::new(PlateStudioApp::new(
                cc,
                state,
                handle,
                generator,
                data_dir,
            )))
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plate_number;

    #[test]
    fn generate_blue_plate_image() {
        let assets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets");
        let gen = PlateGenerator::new(&assets).expect("assets");
        let img = gen.generate("粤C12345", "blue").expect("generate");
        // 默认输出为车头场景图
        assert_eq!(img.width(), crate::generator::SCENE_W);
        assert_eq!(img.height(), crate::generator::SCENE_H);
        let out = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("output/test_粤C12345.png");
        gen.save_image(&img, &out).expect("save");
        assert!(out.exists());
        let plate = gen
            .generate_plate_only("粤C12345", "blue")
            .expect("plate only");
        let scale = crate::generator::RENDER_SCALE;
        assert_eq!(plate.width(), 440 * scale);
        assert_eq!(plate.height(), 140 * scale);
    }

    #[test]
    fn generate_green_plate_image() {
        let assets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets");
        let gen = PlateGenerator::new(&assets).expect("assets");
        let img = gen.generate("粤AD12345", "green_car").expect("generate");
        assert_eq!(img.width(), crate::generator::SCENE_W);
        assert_eq!(img.height(), crate::generator::SCENE_H);
    }

    #[test]
    fn random_plate_valid_length() {
        let mut rng = rand::rng();
        for _ in 0..20 {
            let (plate, color) = plate_number::generate_random(&mut rng, None);
            let n = plate.chars().count();
            assert!((7..=8).contains(&n), "{plate} / {color}");
        }
    }

    #[test]
    fn random_green_plate_has_df() {
        let mut rng = rand::rng();
        for _ in 0..50 {
            let (plate, _) = plate_number::generate_random(&mut rng, Some("green_car"));
            assert!(
                plate_number::is_valid_green_plate(&plate),
                "invalid green: {plate}"
            );
            let third = plate.chars().nth(2).unwrap();
            assert!(third == 'D' || third == 'F', "{plate}");
        }
    }

    #[test]
    fn random_blue_plate_second_is_letter() {
        let mut rng = rand::rng();
        for _ in 0..50 {
            let (plate, _) = plate_number::generate_random(&mut rng, Some("blue"));
            assert!(
                plate_number::is_valid_blue_plate(&plate),
                "invalid blue: {plate}"
            );
            let second = plate.chars().nth(1).unwrap();
            assert!(plate_number::is_letter(second), "pos1 not letter: {plate}");
        }
    }

    #[test]
    fn parse_cli_args_flags() {
        let parsed = parse_args_from([
            "app".into(),
            "--api-only".into(),
            "--port".into(),
            "19000".into(),
        ])
        .unwrap();
        assert!(parsed.api_only);
        assert_eq!(parsed.port, Some(19000));

        let parsed_short =
            parse_args_from(["app".into(), "-p".into(), "18888".into()]).unwrap();
        assert!(!parsed_short.api_only);
        assert_eq!(parsed_short.port, Some(18888));

        let default_args = parse_args_from(["app".into()]).unwrap();
        assert!(!default_args.api_only);
        assert_eq!(default_args.port, None);

        assert!(parse_args_from(["app".into(), "-p".into(), "0".into()]).is_err());
        assert!(parse_args_from(["app".into(), "-p".into(), "abc".into()]).is_err());
        assert!(parse_args_from(["app".into(), "-p".into()]).is_err());
    }

    #[tokio::test]
    async fn bind_listener_custom_conflict_errors() {
        let listener = tokio::net::TcpListener::bind("0.0.0.0:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();

        // 绑定已被占用的端口应明确返回错误
        let res = api::bind_listener(Some(port)).await;
        assert!(res.is_err(), "已占用的指定端口应报错");
    }
}
