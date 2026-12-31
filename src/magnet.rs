use serde::Serialize;
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_notification::NotificationExt;

/// Links opened from the OS that the page hasn't taken yet.
#[derive(Default)]
pub struct Opened(Mutex<Vec<String>>);

/// Same check as the Add dialog's: it and librqbit check the rest, after the user confirms.
fn is_magnet(arg: &str) -> bool {
    arg.get(..8)
        .is_some_and(|start| start.eq_ignore_ascii_case("magnet:?"))
}

/// How `token_to_args` passes the token on.
const TOKEN_ARG: &str = "--activation-token=";

/// Wayland gives focus only to an app with the token of the user's click, which the new process gets
/// in its environment. The single-instance plugin hands the running Clutch only arguments, so
/// restart with the token as one.
#[cfg(all(unix, not(target_os = "macos")))]
pub fn token_to_args() {
    use std::os::unix::process::CommandExt;
    const VAR: &str = "XDG_ACTIVATION_TOKEN";
    let (Ok(token), Ok(exe)) = (std::env::var(VAR), std::env::current_exe()) else {
        return;
    };
    let error = std::process::Command::new(exe)
        .args(std::env::args_os().skip(1))
        .arg(format!("{TOKEN_ARG}{token}"))
        .env_remove(VAR)
        .exec(); // returns only if it failed
    eprintln!("can't pass on the focus token: {error}");
}

/// Handles the arguments of a Clutch the user started: focuses the window, keeps the magnet links
/// for the page, and tells it and the user about them.
pub fn open(app: &AppHandle, args: impl IntoIterator<Item = String>) {
    let args: Vec<String> = args.into_iter().collect();
    focus(app, args.iter().find_map(|a| a.strip_prefix(TOKEN_ARG)));
    let links: Vec<String> = args.into_iter().filter(|a| is_magnet(a)).collect();
    if links.is_empty() {
        return;
    }
    app.state::<Opened>().0.lock().unwrap().extend(links);
    let _ = app.emit("magnet-links", ());
    // Nothing from the link: any web page can open one.
    let notification = app
        .notification()
        .builder()
        .title("Add torrent")
        .body("A magnet link is waiting for you in Clutch.");
    if let Err(e) = notification.show() {
        eprintln!("can't show a notification: {e}");
    }
}

fn focus(app: &AppHandle, token: Option<&str>) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    let _ = window.unminimize();
    let _ = window.show();
    #[cfg(all(unix, not(target_os = "macos")))]
    if let Some(token) = token.map(String::from) {
        use gtk::prelude::GtkWindowExt;
        let main = window.clone();
        let _ = window.run_on_main_thread(move || {
            if let Ok(main) = main.gtk_window() {
                main.set_startup_id(&token); // on a visible window, GTK activates it with the token
            }
        });
        return;
    }
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    let _ = token;
    let _ = window.set_focus();
}

#[tauri::command]
pub fn take_magnet_links(opened: State<'_, Opened>) -> Vec<String> {
    std::mem::take(&mut *opened.0.lock().unwrap())
}

#[derive(Serialize)]
pub struct Handler {
    clutch: bool,
    /// The app that opens magnet links now, if any and known.
    name: Option<String>,
}

#[tauri::command]
pub async fn magnet_handler(app: AppHandle) -> Result<Handler, String> {
    crate::blocking(move || os::handler(&app)).await
}

/// False if the user must still choose Clutch in the system settings, which it opened.
#[tauri::command]
pub async fn make_magnet_default(app: AppHandle) -> Result<bool, String> {
    crate::blocking(move || os::make_default(&app)).await
}

#[cfg(target_os = "macos")]
mod os {
    use super::Handler;
    use objc2_app_kit::NSWorkspace;
    use objc2_foundation::{ns_string, NSBundle, NSError, NSURL};

    pub fn handler(app: &tauri::AppHandle) -> Result<Handler, String> {
        let probe = NSURL::URLWithString(ns_string!("magnet:?")).ok_or("no magnet URL")?;
        let Some(url) = NSWorkspace::sharedWorkspace().URLForApplicationToOpenURL(&probe) else {
            return Ok(Handler {
                clutch: false,
                name: None,
            });
        };
        // By bundle id, not path: any installed copy of Clutch counts.
        let id = NSBundle::bundleWithURL(&url).and_then(|b| b.bundleIdentifier());
        let name = url
            .lastPathComponent()
            .map(|n| n.to_string().trim_end_matches(".app").to_string());
        Ok(Handler {
            clutch: id.is_some_and(|id| id.to_string() == app.config().identifier),
            name,
        })
    }

    pub fn make_default(_app: &tauri::AppHandle) -> Result<bool, String> {
        let app_url = NSBundle::mainBundle().bundleURL();
        if !app_url
            .path()
            .is_some_and(|p| p.to_string().ends_with(".app"))
        {
            return Err("only an installed Clutch.app can open magnet links".into());
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let done = block2::RcBlock::new(move |error: *mut NSError| {
            // SAFETY: AppKit passes null or a valid NSError.
            let _ =
                tx.send(unsafe { error.as_ref() }.map(|e| e.localizedDescription().to_string()));
        });
        NSWorkspace::sharedWorkspace()
            .setDefaultApplicationAtURL_toOpenURLsWithScheme_completionHandler(
                &app_url,
                ns_string!("magnet"),
                Some(&done),
            );
        match rx.recv_timeout(std::time::Duration::from_secs(60)) {
            Ok(None) => Ok(true),
            Ok(Some(error)) => Err(error),
            Err(_) => Err("macOS didn't answer".into()),
        }
    }
}

#[cfg(windows)]
mod os {
    use super::Handler;
    use windows_registry::{CLASSES_ROOT, CURRENT_USER};

    const PROG_ID: &str = "Clutch.Magnet";
    const USER_CHOICE: &str =
        r"Software\Microsoft\Windows\Shell\Associations\UrlAssociations\magnet\UserChoice";

    fn command() -> Result<String, String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        Ok(format!("\"{}\" \"%1\"", exe.display()))
    }

    /// The program a class (`magnet`, or a ProgID) runs, without its folder and `.exe`.
    fn program(class: &str) -> Option<(String, String)> {
        let command = CLASSES_ROOT
            .open(format!(r"{class}\shell\open\command"))
            .ok()?
            .get_string("")
            .ok()?;
        let path = command.trim_start_matches('"');
        let exe = &path[..path.to_ascii_lowercase().find(".exe")?];
        let name = exe.rsplit(['\\', '/']).next()?.to_string();
        Some((command, name))
    }

    pub fn handler(_app: &tauri::AppHandle) -> Result<Handler, String> {
        // A choice in Windows Settings wins over the magnet class.
        if let Ok(prog_id) = CURRENT_USER
            .open(USER_CHOICE)
            .and_then(|k| k.get_string("ProgId"))
        {
            let name = program(&prog_id)
                .map(|(_, name)| name)
                .or(Some(prog_id.clone()));
            return Ok(Handler {
                clutch: prog_id == PROG_ID,
                name,
            });
        }
        Ok(match program("magnet") {
            Some((found, name)) => Handler {
                clutch: command().is_ok_and(|c| c == found),
                name: Some(name),
            },
            None => Handler {
                clutch: false,
                name: None,
            },
        })
    }

    fn set(path: &str, name: &str, value: &str) -> Result<(), String> {
        CURRENT_USER
            .create(path)
            .and_then(|k| k.set_string(name, value))
            .map_err(|e| format!("{path}: {e}"))
    }

    // shortcut: the uninstaller leaves these keys; remove them in its hook if anyone minds.
    pub fn make_default(_app: &tauri::AppHandle) -> Result<bool, String> {
        let command = command()?;
        // A ProgID and Capabilities, so Clutch is listed in Settings ▸ Default apps.
        for class in [PROG_ID, "magnet"] {
            let key = format!(r"Software\Classes\{class}");
            set(&key, "", "URL:Magnet link")?;
            set(&key, "URL Protocol", "")?;
            set(&format!(r"{key}\shell\open\command"), "", &command)?;
        }
        set(r"Software\Clutch\Capabilities", "ApplicationName", "Clutch")?;
        set(
            r"Software\Clutch\Capabilities",
            "ApplicationDescription",
            "Torrents through WireGuard",
        )?;
        set(
            r"Software\Clutch\Capabilities\URLAssociations",
            "magnet",
            PROG_ID,
        )?;
        set(
            r"Software\RegisteredApplications",
            "Clutch",
            r"Software\Clutch\Capabilities",
        )?;
        let chosen = CURRENT_USER
            .open(USER_CHOICE)
            .and_then(|k| k.get_string("ProgId"));
        if chosen.is_ok_and(|p| p != PROG_ID) {
            // Apps can't change the user's choice: they pick Clutch here.
            std::process::Command::new("explorer.exe")
                .arg("ms-settings:defaultapps?registeredAppUser=Clutch")
                .spawn()
                .map_err(|e| e.to_string())?;
            return Ok(false);
        }
        Ok(true)
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod os {
    use super::Handler;
    use std::process::Command;
    use tauri::Manager;

    const DESKTOP_FILE: &str = "clutch-magnet.desktop";
    const MIME: &str = "x-scheme-handler/magnet";

    pub fn handler(_app: &tauri::AppHandle) -> Result<Handler, String> {
        let out = Command::new("xdg-mime")
            .args(["query", "default", MIME])
            .output();
        let out = out.map_err(|e| format!("can't run xdg-mime: {e}"))?;
        let file = String::from_utf8_lossy(&out.stdout)
            .lines()
            .next()
            .unwrap_or("")
            .trim()
            .to_string();
        if file.is_empty() {
            return Ok(Handler {
                clutch: false,
                name: None,
            });
        }
        let clutch = file == DESKTOP_FILE || file == "clutch.desktop";
        Ok(Handler {
            clutch,
            name: Some(file.trim_end_matches(".desktop").to_string()),
        })
    }

    pub fn make_default(app: &tauri::AppHandle) -> Result<bool, String> {
        // An AppImage runs from a temporary mount: point at the AppImage itself.
        let exe = match std::env::var_os("APPIMAGE") {
            Some(path) => path.into(),
            None => std::env::current_exe().map_err(|e| e.to_string())?,
        };
        let dir = app
            .path()
            .data_dir()
            .map_err(|e| e.to_string())?
            .join("applications");
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        // shortcut: the path isn't escaped for Exec; fine unless it holds " ` $ or \.
        let entry = format!(
            "[Desktop Entry]\nType=Application\nName=Clutch\nIcon=clutch\nNoDisplay=true\n\
             Exec=\"{}\" %u\nMimeType={MIME};\n",
            exe.display()
        );
        std::fs::write(dir.join(DESKTOP_FILE), entry).map_err(|e| e.to_string())?;
        let _ = Command::new("update-desktop-database").arg(&dir).status(); // optional
        let status = Command::new("xdg-mime")
            .args(["default", DESKTOP_FILE, MIME])
            .status();
        match status {
            Ok(s) if s.success() => Ok(true),
            Ok(s) => Err(format!("xdg-mime failed ({s})")),
            Err(e) => Err(format!("can't run xdg-mime: {e}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::is_magnet;

    #[test]
    fn only_magnet_links_are_taken_from_arguments() {
        assert!(is_magnet("magnet:?xt=urn:btih:abc"));
        assert!(is_magnet("MAGNET:?xt=urn:btih:abc"));
        assert!(!is_magnet("/usr/bin/clutch"));
        assert!(!is_magnet("--flag"));
        assert!(!is_magnet("magnet:"));
        assert!(!is_magnet("é"));
    }
}
