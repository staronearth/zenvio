pub mod agent;
pub mod approval;
pub mod commands;
pub mod db;
pub mod mcp;
pub mod secrets;
pub mod sync;

use std::sync::Arc;

use tauri::{Emitter, Manager};

use crate::agent::runtime::AgentTurnManager;
use crate::commands::AppServices;
use crate::db::Database;
use crate::mcp::McpManager;
use crate::secrets::OsKeyringSecretStore;
use crate::sync::{SyncEngine, SyncNotification};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            if cfg!(debug_assertions) {
                app.handle().plugin(
                    tauri_plugin_log::Builder::default()
                        .level(log::LevelFilter::Info)
                        .build(),
                )?;
            }

            let data_dir = app.path().app_data_dir()?;
            let db_path = data_dir.join("zenvio.sqlite3");
            let database = Database::open(&db_path)
                .map_err(|err| std::io::Error::other(err.to_string()))?;
            database
                .seed_if_empty()
                .map_err(|err| std::io::Error::other(err.to_string()))?;
            let _ = database.recover_stale_in_flight_outbox();
            let active_human_id = database
                .get_active_human_id()
                .unwrap_or_else(|_| "human_lin".to_string());

            let db = Arc::new(database);
            let secrets: Arc<dyn crate::secrets::SecretStore> =
                Arc::new(OsKeyringSecretStore::default());
            let app_handle = app.handle().clone();
            let sync = Arc::new(SyncEngine::new(
                Arc::clone(&db),
                Arc::clone(&secrets),
                active_human_id,
                Arc::new(move |notification| match notification {
                    SyncNotification::Status(status) => {
                        let _ = app_handle.emit("zenvio://sync/status", &status);
                    }
                    SyncNotification::Event(event) => {
                        let _ = app_handle.emit("zenvio://sync/event", &event);
                    }
                    SyncNotification::Message(msg) => {
                        let _ = app_handle.emit("zenvio://message/received", &msg);
                    }
                    SyncNotification::Conversation(conv) => {
                        let _ = app_handle.emit("zenvio://conversation/updated", &conv);
                    }
                }),
            ));

            if let Ok(cfg) = db.get_relay_config(secrets.as_ref()) {
                if cfg.auto_connect && cfg.has_token {
                    let _ = sync.connect();
                }
            }

            app.manage(AppServices {
                db,
                secrets,
                turns: Arc::new(AgentTurnManager::new()),
                sync,
                mcp: Arc::new(McpManager::new()),
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::workbench_bootstrap,
            commands::conversation_list,
            commands::conversation_create,
            commands::message_list,
            commands::principal_list,
            commands::approval_list,
            commands::message_send,
            commands::approval_decide,
            commands::delegation_rule_list,
            commands::delegation_rule_toggle,
            commands::delegation_rule_delete,
            commands::mcp_server_list,
            commands::mcp_server_save,
            commands::mcp_server_delete,
            commands::mcp_token_set,
            commands::mcp_token_delete,
            commands::mcp_tools_refresh,
            commands::mcp_tool_call,
            commands::a2a_cards_list,
            commands::a2a_tasks_list,
            commands::a2a_task_delegate,
            commands::agent_config_get,
            commands::agent_config_save,
            commands::agent_api_key_set,
            commands::agent_api_key_delete,
            commands::agent_chat_send,
            commands::agent_chat_cancel,
            commands::relay_config_get,
            commands::relay_config_save,
            commands::relay_token_set,
            commands::relay_token_delete,
            commands::sync_status_get,
            commands::sync_connect,
            commands::sync_disconnect,
            commands::sync_trigger,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
