//! Background tasks.

#[allow(unused_imports)]
use super::*;

/// Stop a running task.
#[tauri::command(async)]
#[specta::specta]
pub fn cancel_task(state: State<AppState>, id: String) {
    state.tasks.cancel(&id);
}
