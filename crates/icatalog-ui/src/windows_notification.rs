//! Best-effort Windows scan toasts for native x64 and ARM64 builds.

const APP_ID: &str = "iCatalog.Desktop";

pub fn send(title: &str, body: &str, app_name: &str) {
    // An unpackaged ZIP launch has no installer shortcut. Registering the app ID
    // per user lets it use the same notifier as an MSI installation.
    let _ = register_app(app_name);
    let _ = show(title, body);
}

fn register_app(app_name: &str) -> std::io::Result<()> {
    use winreg::{enums::HKEY_CURRENT_USER, RegKey};

    let current_user = RegKey::predef(HKEY_CURRENT_USER);
    let (app, _) =
        current_user.create_subkey(format!(r"Software\Classes\AppUserModelId\{APP_ID}"))?;
    app.set_value("DisplayName", &app_name)
}

fn show(title: &str, body: &str) -> windows::core::Result<()> {
    use windows::core::{Interface, HSTRING};
    use windows::Data::Xml::Dom::IXmlNode;
    use windows::UI::Notifications::{
        ToastNotification, ToastNotificationManager, ToastTemplateType,
    };

    windows::core::init_mta()?;
    let content = ToastNotificationManager::GetTemplateContent(ToastTemplateType::ToastText02)?;
    let text_nodes = content.GetElementsByTagName(&HSTRING::from("text"))?;
    for (index, value) in [title, body].into_iter().enumerate() {
        let node = text_nodes.Item(index as u32)?;
        let text: IXmlNode = content.CreateTextNode(&HSTRING::from(value))?.cast()?;
        node.AppendChild(&text)?;
    }
    let toast = ToastNotification::CreateToastNotification(&content)?;
    let notifier = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(APP_ID))?;
    notifier.Show(&toast)
}
