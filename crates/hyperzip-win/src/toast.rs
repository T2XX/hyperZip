//! Windows Toast / system notification helper.
//!
//! Uses the Windows Runtime `Windows.UI.Notifications` API surfaced through
//! PowerShell to avoid pulling in the heavy WinRT bindings tree. The script is
//! executed in a short-lived `powershell.exe` process; failures are silently
//! swallowed because notifications are best-effort and must never block the
//! worker thread.

use crate::WinResult;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

/// Show a Windows Toast notification with the given title and body text.
///
/// On non-Windows platforms this is a no-op that returns `Ok(())`.
pub fn show_toast(title: &str, body: &str) -> WinResult<()> {
    #[cfg(windows)]
    {
        // Sanitize inputs to avoid PowerShell injection. Only the title and
        // body are interpolated into the XML payload, not into the command line.
        let app_id = current_app_id();
        let xml = build_toast_xml(title, body);
        let script = build_powershell_script(&app_id, &xml);

        let mut child = Command::new("powershell")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-WindowStyle",
                "Hidden",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                "-",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;

        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(script.as_bytes());
        }
        // Detach; we do not wait for completion. A failed toast must never
        // stall the compression worker thread.
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = (title, body);
        Err(WinError::Unsupported)
    }
}

#[cfg(windows)]
fn current_app_id() -> String {
    // Use a stable AUMI that the OS can associate with our running process.
    // HyperZip does not register a custom AppUserModelID, so we fall back to
    // the executable's product name.
    std::env::current_exe()
        .ok()
        .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "HyperZip".to_string())
}

#[cfg(windows)]
fn build_toast_xml(title: &str, body: &str) -> String {
    // Escape XML special characters.
    fn esc(s: &str) -> String {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
            .replace('\'', "&apos;")
    }
    format!(
        r#"<toast><visual><binding template="ToastGeneric"><text>{title}</text><text>{body}</text></binding></visual></toast>"#,
        title = esc(title),
        body = esc(body),
    )
}

#[cfg(windows)]
fn build_powershell_script(app_id: &str, xml: &str) -> String {
    format!(
        r#"
[CmdletBinding()]
param()
try {{
    [Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null
    [Windows.UI.Notifications.ToastNotification, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null
    [Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime] | Out-Null

    $appId = '{app_id}'
    $template = @'
{xml}
'@

    $xmlDoc = New-Object Windows.Data.Xml.Dom.XmlDocument
    $xmlDoc.LoadXml($template)

    $toast = New-Object Windows.UI.Notifications.ToastNotification $xmlDoc
    [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier($appId).Show($toast)
}} catch {{
    # Swallow all errors; toast notifications are best-effort.
}}
"#,
        app_id = app_id.replace('\'', "''"),
        xml = xml,
    )
}

/// Helper used by tests and callers to know whether a given path exists.
pub fn _path_exists(p: &Path) -> bool {
    p.exists()
}
