use super::*;

impl HyperZipApp {
    /// Re-register the shell integration so the registry reflects the current config
    /// overrides (parity with the Standard's `refresh_shell_menu` command). Does not
    /// re-take archive file associations, matching Standard.
    pub(crate) fn refresh_shell_menu(&mut self) -> Result<(), String> {
        self.register_shell_menu(false)
    }

    /// Register (or refresh) the shell integration, optionally taking file associations.
    pub(crate) fn register_shell_menu(&mut self, associate_extensions: bool) -> Result<(), String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let dir = exe.parent().unwrap_or_else(|| Path::new("."));
        let cli = dir.join("hzip.exe");
        let dll = dir.join("hyperzip_shell.dll");
        let dll_opt = if dll.exists() {
            Some(dll.as_path())
        } else {
            None
        };
        let builtin: Vec<hyperzip_win::shell_reg::BuiltinItemOverride> = self
            .config
            .shell_builtin_overrides
            .iter()
            .map(|o| hyperzip_win::shell_reg::BuiltinItemOverride {
                verb: o.verb.clone(),
                enabled: o.enabled,
                order: o.order,
                submenu: o.submenu.clone(),
            })
            .collect();
        let custom: Vec<hyperzip_win::shell_reg::CustomMenuItem> = self
            .config
            .shell_custom_items
            .iter()
            .filter(|it| it.enabled)
            .map(|it| hyperzip_win::shell_reg::CustomMenuItem {
                verb: it.verb.clone(),
                label: it.label.clone(),
                icon: it.icon.clone(),
                command: it.command.clone(),
                files_only: it.files_only,
                submenu: it.submenu.clone(),
            })
            .collect();
        // Refreshing the menu must not re-take file associations.
        hyperzip_win::shell_reg::register_shell_integration(
            &exe,
            &cli,
            dll_opt,
            associate_extensions,
            &builtin,
            &custom,
        )
        .map_err(|e| e.to_string())?;
        let _ = hyperzip_win::shell_reg::set_active_exe(&exe);
        Ok(())
    }

    /// Enable / disable HyperZip as the default handler for one archive extension.
    ///
    /// The choice is persisted so the GUI can re-apply it on a later start (the
    /// registered executable path follows the installation across updates).
    pub(crate) fn set_extension_assoc(&mut self, ext: &str, enable: bool) -> Result<(), String> {
        if enable {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            hyperzip_win::shell_reg::set_default_for_extension(ext, &exe)
                .map_err(|e| e.to_string())?;
            if !self.config.default_archive_exts.iter().any(|e| e == ext) {
                self.config.default_archive_exts.push(ext.to_string());
            }
        } else {
            hyperzip_win::shell_reg::clear_default_for_extension(ext).map_err(|e| e.to_string())?;
            self.config.default_archive_exts.retain(|e| e != ext);
        }
        let _ = self.config.save();
        Ok(())
    }

    /// Enable / disable HyperZip as the default handler for every supported extension.
    pub(crate) fn set_all_extension_assoc(&mut self, enable: bool) -> Result<(), String> {
        if enable {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            hyperzip_win::shell_reg::set_default_archive_app(&exe).map_err(|e| e.to_string())?;
            self.config.default_archive_exts = hyperzip_win::shell_reg::ASSOCIABLE_EXTENSIONS
                .iter()
                .map(|e| (*e).to_string())
                .collect();
        } else {
            hyperzip_win::shell_reg::clear_default_archive_app().map_err(|e| e.to_string())?;
            self.config.default_archive_exts.clear();
        }
        let _ = self.config.save();
        Ok(())
    }
}
