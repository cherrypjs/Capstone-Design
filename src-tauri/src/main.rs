//! TDFix 데스크톱 앱 (Tauri v2).
//! 화면(ui/)은 invoke('api', { cmd, args }) 하나로 tdfix-service 의 App::dispatch 를 부름.
//! 개발용 HTTP 서버(tdfix-cli serve)와 같은 경로라서 브라우저에서 확인한 동작이 앱에서도 같음.

// 배포 빌드에서는 검은 콘솔 창을 띄우지 않음
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::Arc;

use serde_json::Value;
use tauri::{RunEvent, State};
use tdfix_service::{ApiError, App};

/// 모든 화면 요청의 입구. 파일·SQLite 작업은 막히는 I/O 라서 별도 스레드에서 돌림.
#[tauri::command]
async fn api(core: State<'_, Arc<App>>, cmd: String, args: Option<Value>) -> Result<Value, ApiError> {
    let core = Arc::clone(&core);
    tauri::async_runtime::spawn_blocking(move || core.dispatch(&cmd, args.unwrap_or(Value::Null)))
        .await
        .map_err(|e| ApiError::new("other", format!("내부 오류: {e}")))?
}

fn main() {
    // 설정 읽기 + 인덱스 열기 + 백그라운드 동기화 시작 (공유폴더가 없어도 창은 뜸)
    let core = App::start();
    let for_exit = Arc::clone(&core);
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(core)
        .invoke_handler(tauri::generate_handler![api])
        .build(tauri::generate_context!())
        .expect("TDFix 창을 만들지 못했습니다")
        .run(move |_handle, event| {
            if let RunEvent::Exit = event {
                for_exit.shutdown();
            }
        });
}
