use std::path::Path;

pub const RUN_VALUE_NAME: &str = "Kotha";

pub fn format_run_command(exe_path: &Path) -> String {
    format!("\"{}\" --minimized", exe_path.display())
}

pub fn should_start_minimized(args: &[String]) -> bool {
    args.iter().any(|arg| arg.eq_ignore_ascii_case("--minimized"))
}

#[cfg(windows)]
const RUN_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

#[cfg(windows)]
fn set_run_entry(value_name: &str, exe_path: &Path, enabled: bool) -> Result<(), String> {
    use std::io::ErrorKind;
    use winreg::enums::{HKEY_CURRENT_USER, KEY_SET_VALUE};
    use winreg::RegKey;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    if enabled {
        let (key, _) = hkcu
            .create_subkey(RUN_SUBKEY)
            .map_err(|err| format!("failed to open Windows startup registry key: {err}"))?;
        let command = format_run_command(exe_path);
        key.set_value(value_name, &command)
            .map_err(|err| format!("failed to write Windows startup entry: {err}"))?;
    } else {
        match hkcu.open_subkey_with_flags(RUN_SUBKEY, KEY_SET_VALUE) {
            Ok(key) => match key.delete_value(value_name) {
                Ok(()) => {}
                Err(err) if err.kind() == ErrorKind::NotFound => {}
                Err(err) => {
                    return Err(format!("failed to remove Windows startup entry: {err}"));
                }
            },
            Err(err) if err.kind() == ErrorKind::NotFound => {}
            Err(err) => {
                return Err(format!("failed to open Windows startup registry key: {err}"));
            }
        }
    }
    Ok(())
}

#[cfg(all(windows, test))]
fn has_run_entry(value_name: &str) -> bool {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    hkcu.open_subkey(RUN_SUBKEY)
        .and_then(|key| key.get_value::<String, _>(value_name))
        .map(|val| !val.trim().is_empty())
        .unwrap_or(false)
}

#[cfg(windows)]
pub fn set_launch_on_login(enabled: bool) -> Result<(), String> {
    let exe_path = std::env::current_exe()
        .map_err(|err| format!("failed to resolve current executable path: {err}"))?;
    set_run_entry(RUN_VALUE_NAME, &exe_path, enabled)
}

#[cfg(not(windows))]
pub fn set_launch_on_login(_enabled: bool) -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn formats_quoted_minimized_run_command() {
        let exe = PathBuf::from(r"C:\Program Files\Kotha\kotha.exe");
        assert_eq!(
            format_run_command(&exe),
            r#""C:\Program Files\Kotha\kotha.exe" --minimized"#
        );
    }

    #[test]
    fn detects_minimized_flag_case_insensitively() {
        assert!(should_start_minimized(&[
            "kotha.exe".to_string(),
            "--minimized".to_string()
        ]));
        assert!(should_start_minimized(&[
            "kotha.exe".to_string(),
            "--MINIMIZED".to_string()
        ]));
        assert!(!should_start_minimized(&["kotha.exe".to_string()]));
    }

    #[cfg(windows)]
    #[test]
    fn hkcu_run_entry_round_trips_and_cleans_up() {
        let test_name = "KothaTestAutostartProbe";
        let exe = PathBuf::from(r"C:\Program Files\Kotha\kotha.exe");

        set_run_entry(test_name, &exe, true).expect("enable test run entry");
        assert!(has_run_entry(test_name));

        set_run_entry(test_name, &exe, false).expect("disable test run entry");
        assert!(!has_run_entry(test_name));

        // Idempotent disable when missing
        set_run_entry(test_name, &exe, false).expect("second disable should succeed");
    }
}
