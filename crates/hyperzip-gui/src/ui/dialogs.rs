//! Modal dialog renderers (Compress, Hash, Recovery, Vault, Settings, Password Prompt).

use crate::app::*;
use crate::ui::i18n::{tr, Language, Msg};
use crate::ui::theme;

mod compress;
mod hash_dialog;
mod modals;
mod operation_dialogs;
mod password;
mod recovery;
mod settings;
mod shell;
mod vault;
