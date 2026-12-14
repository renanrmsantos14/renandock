//! renandock' side of HyperTask, the task manager add-on (`addons.rs` installs it; its own repository is `gelenmedya/hypertask`).
//! With the setting `hypertask_for_task_manager` on and the add-on installed, what the dock offers as "Task Manager" (the island's menu
//! of a right click on the empty glass, the Start panel's system menu) starts HyperTask instead of Windows' `taskmgr.exe`. Off, or
//! with the add-on not installed, it is Windows' own, as before. Windows' Task Manager itself, its Ctrl+Shift+Esc and the system's
//! settings are never touched.
//!
//! HOW IT IS STARTED. HyperTask follows rustyfiles' look from rustyfiles' `settings.toml` (light/dark/black, accent, material, theme
//! folder), found in `RUSTYFILES_CONFIG_DIR` when set; renandock' `settings.toml` has the same keys, so that variable is set to
//! renandock' own settings folder and HyperTask follows renandock, also when the theme is changed while it is open. `--theme` and
//! `--lang` are passed as well: the theme is what HyperTask uses while it cannot read that file, and the language comes only from
//! `--lang`.
//! HyperTask is a windowed program (no console); it is started with `CREATE_NO_WINDOW` all the same, so that no console can flash.
//! It keeps one window per user (a named pipe): a second start brings the open one forward.
//! When HyperTask restarts itself as administrator, Windows does not hand the elevated copy this environment: that copy reads
//! `%APPDATA%\rustyfiles` and, with no file there, the `--theme` it passes on.

use std::path::Path;

use crate::i18n::Lang;
use crate::settings::{Settings, ThemePref};

pub const ID: &str = "hypertask";

/// The variable HyperTask reads its settings folder from.
const CONFIG_VAR: &str = "RUSTYFILES_CONFIG_DIR";

/// The theme as HyperTask's `--theme` takes it (rustyfiles' stored values).
fn theme_arg(t: ThemePref) -> &'static str {
    match t {
        ThemePref::System => "system",
        ThemePref::Light => "light",
        ThemePref::Dark => "dark",
        ThemePref::Black => "black",
    }
}

/// What HyperTask is started with when the dock's "Task Manager" is to be HyperTask: `None` while the setting is off (off by default).
/// Read on the UI thread; whether the add-on is installed is asked by [`task_manager_command`], off it.
pub fn wanted(s: &Settings) -> Option<(ThemePref, Lang)> {
    s.hypertask_for_task_manager.then_some((s.theme, s.language))
}

/// The start of HyperTask, or `None` when the add-on is not installed (Windows' Task Manager is started then). Reads the add-on's
/// folder: not on the UI thread.
pub fn task_manager_command((theme, lang): (ThemePref, Lang)) -> Option<std::process::Command> {
    let exe = crate::addons::program(ID)?;
    Some(command(&exe, theme, lang, crate::settings::app_dir().as_deref()))
}

/// `exe` with `--theme` and `--lang`, renandock' settings folder as its settings folder, and no console.
fn command(exe: &Path, theme: ThemePref, lang: Lang, config_dir: Option<&Path>) -> std::process::Command {
    let mut cmd = std::process::Command::new(exe);
    cmd.args(["--theme", theme_arg(theme), "--lang", lang.code()]);
    if let Some(d) = config_dir {
        cmd.env(CONFIG_VAR, d);
    }
    if let Some(dir) = exe.parent() {
        cmd.current_dir(dir);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_off_by_default_also_in_an_older_settings_file() {
        assert_eq!(wanted(&Settings::default()), None);
        assert_eq!(wanted(&Settings::parse_lenient_pub("theme = 'dark'\n").unwrap()), None);
        let on = Settings::parse_lenient_pub("hypertask_for_task_manager = true\ntheme = 'black'\nlanguage = 'en'\n").unwrap();
        assert_eq!(wanted(&on), Some((ThemePref::Black, Lang::En)));
    }

    #[test]
    fn the_start_passes_theme_and_language_and_points_hypertask_at_renandocks_settings() {
        let exe = Path::new(r"C:\x\hypertask.exe");
        let cfg = Path::new(r"C:\Users\u\AppData\Roaming\renandock");
        let cmd = command(exe, ThemePref::Dark, Lang::En, Some(cfg));
        assert_eq!(cmd.get_program(), exe.as_os_str());
        assert_eq!(cmd.get_args().collect::<Vec<_>>(), ["--theme", "dark", "--lang", "en"]);
        assert_eq!(cmd.get_envs().collect::<Vec<_>>(), [(std::ffi::OsStr::new(CONFIG_VAR), Some(cfg.as_os_str()))]);
        let system = command(exe, ThemePref::System, Lang::System, None);
        assert_eq!(system.get_args().collect::<Vec<_>>(), ["--theme", "system", "--lang", "system"]);
        assert_eq!(system.get_envs().count(), 0, "without a settings folder the variable is left alone (HyperTask uses --theme)");
    }
}
