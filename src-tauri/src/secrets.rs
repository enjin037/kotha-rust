use keyring::{Entry, Error as KeyringError};

const SERVICE_NAME: &str = "com.enjin037.kotha";
const GEMINI_KEY_ACCOUNT: &str = "gemini_api_key";

fn entry() -> Result<Entry, String> {
    Entry::new(SERVICE_NAME, GEMINI_KEY_ACCOUNT)
        .map_err(|err| format!("Failed to access Windows Credential Manager: {err}"))
}

pub fn get_gemini_api_key() -> Result<Option<String>, String> {
    let entry = entry()?;
    match entry.get_password() {
        Ok(value) => {
            let trimmed = value.trim().to_string();
            if trimmed.is_empty() {
                Ok(None)
            } else {
                Ok(Some(trimmed))
            }
        }
        Err(KeyringError::NoEntry) => Ok(None),
        Err(err) => Err(format!("Failed to read Credential Manager: {err}")),
    }
}

pub fn has_gemini_api_key() -> Result<bool, String> {
    Ok(get_gemini_api_key()?.is_some())
}

pub fn set_gemini_api_key(api_key: &str) -> Result<(), String> {
    let trimmed = api_key.trim();
    if trimmed.is_empty() {
        return Err("API key cannot be empty. Use Clear to remove an existing key.".to_string());
    }
    let entry = entry()?;
    entry
        .set_password(trimmed)
        .map_err(|err| format!("Failed to store API key in Credential Manager: {err}"))
}

pub fn clear_gemini_api_key() -> Result<(), String> {
    let entry = entry()?;
    match entry.delete_credential() {
        Ok(()) | Err(KeyringError::NoEntry) => Ok(()),
        Err(err) => Err(format!("Failed to delete API key from Credential Manager: {err}")),
    }
}
