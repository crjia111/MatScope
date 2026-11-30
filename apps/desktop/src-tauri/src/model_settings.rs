use crate::env_of;
use tauri::AppHandle;

#[tauri::command]
pub async fn model_settings_list(
    app: AppHandle,
) -> Result<osd_core::model_settings::ModelSettingsSnapshot, String> {
    let env = env_of(&app);
    crate::run_blocking(move || osd_core::model_settings::list(&env)).await
}

#[tauri::command]
pub async fn model_settings_save(
    app: AppHandle,
    input: osd_core::model_settings::SaveModelSettings,
) -> Result<osd_core::model_settings::ModelSettingsSnapshot, String> {
    let env = env_of(&app);
    crate::run_blocking(move || {
        osd_core::workflow_runtime::configuration_guard(&env, || {
            osd_core::model_settings::save(&env, input)
        })
    })
    .await
}

#[tauri::command]
pub async fn model_settings_discover(
    app: AppHandle,
    input: osd_core::model_settings::DiscoverModelSettings,
) -> Result<osd_core::model_settings::DiscoveredModelSettings, String> {
    let env = env_of(&app);
    crate::run_blocking(move || osd_core::model_settings::discover(&env, input)).await
}

#[tauri::command]
pub async fn model_settings_test(
    app: AppHandle,
    input: osd_core::workflow_runtime::ModelTestRequest,
) -> osd_core::workflow_runtime::ModelTestResult {
    let env = env_of(&app);
    let model_id = input.model_id.clone();
    let test_type = input.test_type;
    tauri::async_runtime::spawn_blocking(move || {
        osd_core::workflow_runtime::test_model(&env, input)
    })
    .await
    .unwrap_or_else(|e| osd_core::workflow_runtime::ModelTestResult {
        status: "failed",
        model_id,
        test_type,
        checked_at: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64,
        error: Some(format!("blocking task failed: {e}")),
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn run_blocking_with_reqwest_blocking_does_not_panic() {
        tauri::async_runtime::block_on(async {
            let result = crate::run_blocking(|| {
                let root = std::env::temp_dir().join(format!(
                    "matscope-tauri-blocking-{}",
                    osd_core::runtime::random_hex(8)
                ));
                let env = osd_core::Env::new(
                    root.clone(),
                    root.join("res"),
                    Some(root.join("ws")),
                    "test".into(),
                );
                let init = osd_core::model_settings::list(&env)?;
                let saved = osd_core::workflow_runtime::configuration_guard(&env, || {
                    osd_core::model_settings::save(
                        &env,
                        osd_core::model_settings::SaveModelSettings {
                            expected_revision: init.revision,
                            change: osd_core::model_settings::ModelSettingsChange::SetShareLocalConfig {
                                enabled: true,
                            },
                        },
                    )
                })
                .map(|_| ());
                let listener = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
                let addr = listener.local_addr().map_err(|e| e.to_string())?;
                let handle = std::thread::spawn(move || {
                    use std::io::{Read, Write};
                    for _ in 0..2 {
                        if let Ok((mut stream, _)) = listener.accept() {
                            let mut buf = [0u8; 1024];
                            let n = stream.read(&mut buf).unwrap_or(0);
                            let req = String::from_utf8_lossy(&buf[..n]);
                            if req.starts_with("GET /api/tags") {
                                let _ = write!(
                                    stream,
                                    "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                                );
                            } else {
                                let body = r#"{"data":[{"id":"test-m"}]}"#;
                                let _ = write!(
                                    stream,
                                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                                    body.len(),
                                    body
                                );
                            }
                        }
                    }
                });
                let imported = osd_core::runtime::import_opencode_login(&env).map(|_| ());
                let probed = osd_core::model_probe::probe_endpoint_models(
                    &format!("http://{addr}/v1"),
                    Some("k"),
                    "openai",
                )
                .map(|_| ());
                let _ = handle.join();
                let _ = std::fs::remove_dir_all(&root);
                saved.and(imported).and(probed)
            })
            .await;
            assert!(result.is_ok(), "run_blocking failed or panicked: {result:?}");
        });
    }
}
