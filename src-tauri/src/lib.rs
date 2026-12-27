pub mod agent;
pub mod commands;
pub mod db;
pub mod secrets;

use std::sync::Arc;

use tauri::Manager;

use crate::agent::runtime::AgentTurnManager;
use crate::commands::AppServices;
use crate::db::Database;
use crate::secrets::OsKeyringSecretStore;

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

            app.manage(AppServices {
                db: Arc::new(database),
                secrets: Arc::new(OsKeyringSecretStore::default()),
                turns: Arc::new(AgentTurnManager::new()),
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::workbench_bootstrap,
            commands::conversation_list,
            commands::message_list,
            commands::principal_list,
            commands::approval_list,
            commands::message_send,
            commands::approval_decide,
            commands::agent_config_get,
            commands::agent_config_save,
            commands::agent_api_key_set,
            commands::agent_api_key_delete,
            commands::agent_chat_send,
            commands::agent_chat_cancel,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
