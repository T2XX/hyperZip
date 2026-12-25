//! Password-vault auto-unlock and Windows Hello policy.

use super::*;

impl HyperZipApp {
    pub(crate) fn vault_auto_try(&self) -> bool {
        self.config.auto_try_vault
            && (!self.config.require_windows_hello_for_vault || self.vault_unlocked)
    }

    pub(crate) fn apply_require_windows_hello(&mut self, enable: bool) -> bool {
        if enable == self.config.require_windows_hello_for_vault {
            return true;
        }
        if !enable
            && self.config.require_windows_hello_for_vault
            && PasswordVault::verify_with_windows_hello(crate::ui::i18n::tr(
                self.config.language,
                crate::ui::i18n::Msg::HelloClosePrompt,
            ))
            .is_err()
        {
            let msg =
                crate::ui::i18n::tr(self.config.language, crate::ui::i18n::Msg::HelloCloseFailed)
                    .to_string();
            self.vault_hello_status = msg.clone();
            self.status_message = msg;
            self.status_is_error = true;
            return false;
        }
        self.config.require_windows_hello_for_vault = enable;
        if enable {
            self.vault_unlocked = false;
            self.vault_entries.clear();
        } else {
            self.vault_unlocked = true;
            self.vault_entries = PasswordVault::open_default()
                .map(|v| v.list())
                .unwrap_or_default();
        }
        self.vault_hello_status.clear();
        let _ = self.config.save();
        true
    }
}
