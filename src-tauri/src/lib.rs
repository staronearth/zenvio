pub mod commands;
pub mod db;

use tauri::Manager;

use crate::db::Database;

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
                .map_err(|err| std::io::Error::new(std::io::ErrorKind::Other, err.to_string()))?;
            database
                .seed_if_empty()
                .map_err(|err| std::io::Error::new(std::io::ErrorKind::Other, err.to_string()))?;
            app.manage(database);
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
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
