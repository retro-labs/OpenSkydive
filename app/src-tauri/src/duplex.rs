// SPDX-License-Identifier: GPL-3.0-only

//! Probe the local gateway without reserving a worker or requesting capture permissions.

use std::time::Duration;

use serde::{Deserialize, Serialize};

#[derive(Deserialize)]
struct Gateway {
    gateway_healthy: bool,
    idle_workers: usize,
    loading_workers: usize,
    busy_workers: usize,
    duplex_workers: usize,
}

#[derive(Serialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum Availability {
    Ready,
    Warming,
    Occupied,
    Offline,
    Unavailable,
}

async fn probe() -> Option<Availability> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(2))
        .build()
        .ok()?;
    let mut response = match client.get("http://127.0.0.1:8006/status").send().await {
        Err(e) if e.is_connect() => return Some(Availability::Offline),
        Ok(response) if response.status().is_success() => response,
        _ => return None,
    };
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if bytes.len() + chunk.len() > 65536 {
            return None;
        }
        bytes.extend_from_slice(&chunk);
    }
    let status: Gateway = serde_json::from_slice(&bytes).ok()?;
    match status {
        Gateway {
            gateway_healthy: false, ..
        } => None,
        Gateway { idle_workers: 1.., .. } => Some(Availability::Ready),
        Gateway {
            loading_workers: 1.., ..
        } => Some(Availability::Warming),
        _ if status.busy_workers > 0 || status.duplex_workers > 0 => Some(Availability::Occupied),
        _ => None,
    }
}

#[tauri::command]
pub async fn comni_status() -> Availability {
    probe().await.unwrap_or(Availability::Unavailable)
}

/// Open the user's known local launcher in Terminal, only on explicit request. The
/// gateway outlives the call; hanging up must not terminate unrelated Comni sessions.
#[tauri::command]
pub async fn open_comni() -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        if probe().await != Some(Availability::Offline) {
            return Err("端口 8006 已在使用，请重新检查服务".into());
        }
        let file = std::env::home_dir()
            .ok_or("找不到用户目录")?
            .join(".comni/local/start.command");
        tauri::async_runtime::spawn_blocking(move || {
            if !file.is_file() {
                return Err("未找到 ~/.comni/local/start.command，请先安装并启动本机 Comni 服务".to_string());
            }
            let status = std::process::Command::new("/usr/bin/open").arg("-g").arg(file).status();
            if status.is_ok_and(|s| s.success()) {
                Ok(())
            } else {
                Err("无法启动 Comni，请在终端检查启动脚本".to_string())
            }
        })
        .await
        .map_err(|e| e.to_string())?
    }
    #[cfg(not(target_os = "macos"))]
    Err("视频双工目前仅支持 macOS".into())
}
