// Prevent additional console window on Windows in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_fs::init())
        .invoke_handler(tauri::generate_handler![
            commands::load_design,
            commands::save_design,
            commands::run_turn,
            commands::run_turn_stream,
            commands::load_trace,
            commands::list_runs,
            commands::get_run,
            commands::delete_run,
            commands::list_conversations,
            commands::create_conversation,
            commands::delete_conversation,
            commands::rename_conversation,
            commands::get_conversation_turns,
            commands::send_message_stream,
            commands::run_compare_stream,
            commands::usage_totals,
            commands::usage_sessions,
            commands::usage_by_dimension,
            commands::usage_import,
            commands::load_provider_config,
            commands::save_provider_config,
            commands::test_provider_connection,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}