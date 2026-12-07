use tauri::menu::{Menu, MenuBuilder, MenuEvent, MenuItemBuilder, PredefinedMenuItem, SubmenuBuilder};
use tauri::{AppHandle, Emitter, Manager, Runtime, WebviewWindow};

/// Event name emitted to the frontend whenever a native macOS menu action is triggered.
pub const MENU_ACTION_EVENT: &str = "silicokit://menu-action";

/// Canonical menu item specification for unit testing and consistency verification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MenuActionSpec {
    pub id: &'static str,
    pub label: &'static str,
    pub accelerator: Option<&'static str>,
}

/// Complete list of custom menu actions emitted via `MENU_ACTION_EVENT` (plus `close_window`).
pub const CUSTOM_MENU_ACTIONS: &[MenuActionSpec] = &[
    // SilicoKit app menu
    MenuActionSpec {
        id: "open_settings",
        label: "Settings…",
        accelerator: Some("CmdOrCtrl+,"),
    },
    // File menu
    MenuActionSpec {
        id: "new_experiment",
        label: "New Experiment",
        accelerator: Some("CmdOrCtrl+N"),
    },
    MenuActionSpec {
        id: "new_project",
        label: "New Project…",
        accelerator: Some("CmdOrCtrl+Shift+N"),
    },
    MenuActionSpec {
        id: "open_project",
        label: "Open Project…",
        accelerator: Some("CmdOrCtrl+O"),
    },
    MenuActionSpec {
        id: "save",
        label: "Save",
        accelerator: Some("CmdOrCtrl+S"),
    },
    MenuActionSpec {
        id: "save_as",
        label: "Save As / Duplicate…",
        accelerator: Some("CmdOrCtrl+Shift+S"),
    },
    MenuActionSpec {
        id: "close_tab",
        label: "Close Tab",
        accelerator: Some("CmdOrCtrl+W"),
    },
    MenuActionSpec {
        id: "close_window",
        label: "Close Window",
        accelerator: Some("CmdOrCtrl+Shift+W"),
    },
    // Edit menu (search additions alongside native Undo/Redo/Cut/Copy/Paste/Select All)
    MenuActionSpec {
        id: "find_in_view",
        label: "Find…",
        accelerator: Some("CmdOrCtrl+F"),
    },
    MenuActionSpec {
        id: "find_in_project",
        label: "Find in Project…",
        accelerator: Some("CmdOrCtrl+Shift+F"),
    },
    // View menu
    MenuActionSpec {
        id: "command_palette",
        label: "Command Palette…",
        accelerator: Some("CmdOrCtrl+K"),
    },
    MenuActionSpec {
        id: "command_palette_alt",
        label: "Show All Commands…",
        accelerator: Some("CmdOrCtrl+Shift+P"),
    },
    MenuActionSpec {
        id: "toggle_sidebar",
        label: "Toggle Project Sidebar",
        accelerator: Some("CmdOrCtrl+B"),
    },
    MenuActionSpec {
        id: "toggle_bottom_drawer",
        label: "Toggle Logs & Terminal Drawer",
        accelerator: Some("CmdOrCtrl+J"),
    },
    MenuActionSpec {
        id: "toggle_agent_pane",
        label: "Toggle Optional Assistant Pane",
        accelerator: Some("CmdOrCtrl+Shift+A"),
    },
    // Tabs menu
    MenuActionSpec {
        id: "new_tab",
        label: "New Tab",
        accelerator: Some("CmdOrCtrl+T"),
    },
    MenuActionSpec {
        id: "reopen_closed_tab",
        label: "Reopen Closed Tab",
        accelerator: Some("CmdOrCtrl+Shift+T"),
    },
    MenuActionSpec {
        id: "prev_tab",
        label: "Previous Tab",
        accelerator: Some("CmdOrCtrl+Alt+Left"),
    },
    MenuActionSpec {
        id: "next_tab",
        label: "Next Tab",
        accelerator: Some("CmdOrCtrl+Alt+Right"),
    },
    MenuActionSpec {
        id: "toggle_pin_tab",
        label: "Pin / Unpin Active Tab",
        accelerator: None,
    },
    MenuActionSpec {
        id: "close_other_tabs",
        label: "Close Other Tabs",
        accelerator: None,
    },
    MenuActionSpec {
        id: "close_all_tabs",
        label: "Close All Tabs",
        accelerator: None,
    },
    // Experiment menu
    MenuActionSpec {
        id: "validate_experiment",
        label: "Validate Preflight",
        accelerator: Some("CmdOrCtrl+Shift+V"),
    },
    MenuActionSpec {
        id: "run_experiment",
        label: "Run Experiment",
        accelerator: Some("CmdOrCtrl+Return"),
    },
    MenuActionSpec {
        id: "cancel_or_stop",
        label: "Cancel Run / Stop",
        accelerator: Some("CmdOrCtrl+."),
    },
    MenuActionSpec {
        id: "open_models",
        label: "Scientific Model Library",
        accelerator: None,
    },
    MenuActionSpec {
        id: "open_compute_queue",
        label: "Compute Queue",
        accelerator: None,
    },
    // Help menu
    MenuActionSpec {
        id: "keyboard_shortcuts",
        label: "Keyboard Shortcuts Reference",
        accelerator: Some("CmdOrCtrl+/"),
    },
    MenuActionSpec {
        id: "open_welcome",
        label: "Welcome & Examples",
        accelerator: None,
    },
];

fn item<R: Runtime>(
    app: &AppHandle<R>,
    id: &str,
    label: &str,
    accelerator: Option<&str>,
) -> tauri::Result<tauri::menu::MenuItem<R>> {
    let mut builder = MenuItemBuilder::with_id(id, label);
    if let Some(accel) = accelerator {
        builder = builder.accelerator(accel);
    }
    builder.build(app)
}

/// Builds the full native macOS IDE menu bar for SilicoKit:
/// `SilicoKit`, `File`, `Edit`, `View`, `Tabs`, `Experiment`, `Window`, `Help`.
///
/// CRITICAL macOS FIX:
/// `Cmd+W` is bound to custom item `"close_tab"` (NEVER `PredefinedMenuItem::close_window`)
/// so pressing `Cmd+W` closes the active workspace tab instead of killing the entire window.
/// `Cmd+Shift+W` is bound to `"close_window"` to explicitly close the window.
pub fn build_app_menu<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<Menu<R>> {
    // 1. SilicoKit (App menu on macOS)
    let app_submenu = SubmenuBuilder::new(app, "SilicoKit")
        .item(&PredefinedMenuItem::about(app, Some("About SilicoKit"), None)?)
        .separator()
        .item(&item(app, "open_settings", "Settings…", Some("CmdOrCtrl+,"))?)
        .separator()
        .item(&PredefinedMenuItem::services(app, None)?)
        .separator()
        .item(&PredefinedMenuItem::hide(app, None)?)
        .item(&PredefinedMenuItem::hide_others(app, None)?)
        .item(&PredefinedMenuItem::show_all(app, None)?)
        .separator()
        .item(&PredefinedMenuItem::quit(app, Some("Quit SilicoKit"))?)
        .build()?;

    // 2. File menu
    let file_submenu = SubmenuBuilder::new(app, "File")
        .item(&item(app, "new_experiment", "New Experiment", Some("CmdOrCtrl+N"))?)
        .item(&item(app, "new_project", "New Project…", Some("CmdOrCtrl+Shift+N"))?)
        .item(&item(app, "open_project", "Open Project…", Some("CmdOrCtrl+O"))?)
        .separator()
        .item(&item(app, "save", "Save", Some("CmdOrCtrl+S"))?)
        .item(&item(app, "save_as", "Save As / Duplicate…", Some("CmdOrCtrl+Shift+S"))?)
        .separator()
        .item(&item(app, "close_tab", "Close Tab", Some("CmdOrCtrl+W"))?)
        .item(&item(app, "close_window", "Close Window", Some("CmdOrCtrl+Shift+W"))?)
        .build()?;

    // 3. Edit menu (keeps native Cocoa Undo/Redo/Cut/Copy/Paste/Select All intact for inputs & PTY)
    let edit_submenu = SubmenuBuilder::new(app, "Edit")
        .item(&PredefinedMenuItem::undo(app, None)?)
        .item(&PredefinedMenuItem::redo(app, None)?)
        .separator()
        .item(&PredefinedMenuItem::cut(app, None)?)
        .item(&PredefinedMenuItem::copy(app, None)?)
        .item(&PredefinedMenuItem::paste(app, None)?)
        .item(&PredefinedMenuItem::select_all(app, None)?)
        .separator()
        .item(&item(app, "find_in_view", "Find…", Some("CmdOrCtrl+F"))?)
        .item(&item(app, "find_in_project", "Find in Project…", Some("CmdOrCtrl+Shift+F"))?)
        .build()?;

    // 4. View menu
    let view_submenu = SubmenuBuilder::new(app, "View")
        .item(&item(app, "command_palette", "Command Palette…", Some("CmdOrCtrl+K"))?)
        .item(&item(app, "command_palette_alt", "Show All Commands…", Some("CmdOrCtrl+Shift+P"))?)
        .separator()
        .item(&item(app, "toggle_sidebar", "Toggle Project Sidebar", Some("CmdOrCtrl+B"))?)
        .item(&item(
            app,
            "toggle_bottom_drawer",
            "Toggle Logs & Terminal Drawer",
            Some("CmdOrCtrl+J"),
        )?)
        .item(&item(
            app,
            "toggle_agent_pane",
            "Toggle Optional Assistant Pane",
            Some("CmdOrCtrl+Shift+A"),
        )?)
        .separator()
        .item(&PredefinedMenuItem::fullscreen(app, None)?)
        .build()?;

    // 5. Tabs menu
    let tabs_submenu = SubmenuBuilder::new(app, "Tabs")
        .item(&item(app, "new_tab", "New Tab", Some("CmdOrCtrl+T"))?)
        .item(&item(app, "reopen_closed_tab", "Reopen Closed Tab", Some("CmdOrCtrl+Shift+T"))?)
        .separator()
        .item(&item(app, "prev_tab", "Previous Tab", Some("CmdOrCtrl+Alt+Left"))?)
        .item(&item(app, "next_tab", "Next Tab", Some("CmdOrCtrl+Alt+Right"))?)
        .separator()
        .item(&item(app, "toggle_pin_tab", "Pin / Unpin Active Tab", None)?)
        .item(&item(app, "close_other_tabs", "Close Other Tabs", None)?)
        .item(&item(app, "close_all_tabs", "Close All Tabs", None)?)
        .build()?;

    // 6. Experiment menu
    let experiment_submenu = SubmenuBuilder::new(app, "Experiment")
        .item(&item(
            app,
            "validate_experiment",
            "Validate Preflight",
            Some("CmdOrCtrl+Shift+V"),
        )?)
        .item(&item(app, "run_experiment", "Run Experiment", Some("CmdOrCtrl+Return"))?)
        .item(&item(app, "cancel_or_stop", "Cancel Run / Stop", Some("CmdOrCtrl+."))?)
        .separator()
        .item(&item(app, "open_models", "Scientific Model Library", None)?)
        .item(&item(app, "open_compute_queue", "Compute Queue", None)?)
        .build()?;

    // 7. Window menu (intentionally omits PredefinedMenuItem::close_window to protect Cmd+W)
    let window_submenu = SubmenuBuilder::new(app, "Window")
        .item(&PredefinedMenuItem::minimize(app, None)?)
        .item(&PredefinedMenuItem::maximize(app, None)?)
        .build()?;

    // 8. Help menu
    let help_submenu = SubmenuBuilder::new(app, "Help")
        .item(&item(
            app,
            "keyboard_shortcuts",
            "Keyboard Shortcuts Reference",
            Some("CmdOrCtrl+/"),
        )?)
        .item(&item(app, "open_welcome", "Welcome & Examples", None)?)
        .build()?;

    MenuBuilder::new(app)
        .item(&app_submenu)
        .item(&file_submenu)
        .item(&edit_submenu)
        .item(&view_submenu)
        .item(&tabs_submenu)
        .item(&experiment_submenu)
        .item(&window_submenu)
        .item(&help_submenu)
        .build()
}

/// Handles native macOS menu bar events.
/// - `"close_window"` closes the focused (or main) WebviewWindow directly.
/// - All other custom items emit `MENU_ACTION_EVENT` (`"silicokit://menu-action"`) with the action ID.
pub fn handle_menu_event<R: Runtime>(app: &AppHandle<R>, event: MenuEvent) {
    let id = event.id().as_ref();
    if id == "close_window" {
        if let Some(win) = app
            .webview_windows()
            .into_values()
            .find(|w| w.is_focused().unwrap_or(false))
            .or_else(|| app.get_webview_window("main"))
        {
            let _ = win.close();
        }
        return;
    }

    let _ = app.emit(MENU_ACTION_EVENT, id);
}

/// Closes the current WebviewWindow when invoked from the frontend
/// (e.g., when `Cmd+W` is pressed with zero closable workspace tabs remaining).
#[tauri::command]
pub fn window_close_current(window: WebviewWindow) -> Result<(), String> {
    window.close().map_err(|err| err.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cmd_w_is_bound_to_close_tab_and_cmd_shift_w_to_close_window() {
        let close_tab = CUSTOM_MENU_ACTIONS
            .iter()
            .find(|a| a.id == "close_tab")
            .expect("close_tab menu action must exist");
        assert_eq!(close_tab.accelerator, Some("CmdOrCtrl+W"));

        let close_window = CUSTOM_MENU_ACTIONS
            .iter()
            .find(|a| a.id == "close_window")
            .expect("close_window menu action must exist");
        assert_eq!(close_window.accelerator, Some("CmdOrCtrl+Shift+W"));
    }

    #[test]
    fn all_section_7_accelerators_are_registered_without_conflicts() {
        let required = [
            ("close_tab", "CmdOrCtrl+W"),
            ("close_window", "CmdOrCtrl+Shift+W"),
            ("new_tab", "CmdOrCtrl+T"),
            ("reopen_closed_tab", "CmdOrCtrl+Shift+T"),
            ("prev_tab", "CmdOrCtrl+Alt+Left"),
            ("next_tab", "CmdOrCtrl+Alt+Right"),
            ("new_experiment", "CmdOrCtrl+N"),
            ("open_project", "CmdOrCtrl+O"),
            ("save", "CmdOrCtrl+S"),
            ("save_as", "CmdOrCtrl+Shift+S"),
            ("find_in_view", "CmdOrCtrl+F"),
            ("find_in_project", "CmdOrCtrl+Shift+F"),
            ("command_palette", "CmdOrCtrl+K"),
            ("command_palette_alt", "CmdOrCtrl+Shift+P"),
            ("toggle_sidebar", "CmdOrCtrl+B"),
            ("toggle_bottom_drawer", "CmdOrCtrl+J"),
            ("open_settings", "CmdOrCtrl+,"),
            ("keyboard_shortcuts", "CmdOrCtrl+/"),
            ("run_experiment", "CmdOrCtrl+Return"),
            ("cancel_or_stop", "CmdOrCtrl+."),
        ];

        for (id, accel) in required {
            let found = CUSTOM_MENU_ACTIONS
                .iter()
                .find(|a| a.id == id)
                .unwrap_or_else(|| panic!("Missing menu action {id}"));
            assert_eq!(found.accelerator, Some(accel), "Accelerator mismatch for {id}");
        }

        // Verify zero duplicate accelerators across custom menu actions
        let mut seen = std::collections::BTreeSet::new();
        for spec in CUSTOM_MENU_ACTIONS {
            if let Some(acc) = spec.accelerator {
                assert!(
                    seen.insert(acc),
                    "Duplicate accelerator '{acc}' on menu action '{}'",
                    spec.id
                );
            }
        }
    }

    #[test]
    fn menu_source_never_uses_predefined_close_window() {
        // Guard against regressing Cmd+W to PredefinedMenuItem::close_window in executable code
        let src = include_str!("menu.rs");
        let needle = concat!("PredefinedMenuItem", "::close_window");
        let build_fn_start = src.find("pub fn build_app_menu").unwrap();
        let build_fn_end = src.find("pub fn handle_menu_event").unwrap();
        let build_body = &src[build_fn_start..build_fn_end];
        let has_code_usage = build_body
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .any(|line| line.contains(needle));
        assert!(
            !has_code_usage,
            "build_app_menu must never register PredefinedMenuItem::close_window"
        );
    }
}
