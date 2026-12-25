use crate::cli::args::ShellCmd;
use anyhow::{bail, Result};
use hyperzip_core::config::is_portable_mode;
use std::path::Path;

pub(crate) fn run(action: ShellCmd) -> Result<()> {
    match action {
        ShellCmd::Register { associate } => {
            if is_portable_mode() {
                bail!("Portable mode is active; refusing to write Windows Registry keys.");
            }
            let exe = std::env::current_exe()?;
            let dir = exe.parent().unwrap_or_else(|| Path::new("."));
            let gui = dir.join("hyperzip.exe");
            let cli_path = dir.join("hzip.exe");
            let dll = dir.join("hyperzip_shell.dll");
            let dll_opt = if dll.exists() {
                Some(dll.as_path())
            } else {
                None
            };
            hyperzip_win::shell_reg::register_shell_integration(
                &gui,
                &cli_path,
                dll_opt,
                associate,
                &[],
                &[],
            )?;
            println!("Registered HyperZip Windows Explorer context menu.");
        }
        ShellCmd::Unregister => {
            hyperzip_win::shell_reg::unregister_shell_integration()?;
            println!("Unregistered HyperZip Windows Explorer shell entries.");
        }
    }
    Ok(())
}
