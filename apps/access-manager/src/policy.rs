//! Read-only view of Windows management policy overrides under `HKLM\SOFTWARE\NDI`.
//!
//! Only the Windows build touches the registry, and only through
//! `RegKey::open_subkey` (which opens with `KEY_READ`) and the read-only
//! enumeration helpers. No value is ever written or deleted, and no privilege
//! is requested. Other platforms report [`PolicySnapshot::NotApplicable`].

#[cfg(windows)]
use crate::settings::{REDACTED, is_secret_key};

/// Registry key (relative to `HKEY_LOCAL_MACHINE`) that holds NDI policy overrides.
#[cfg(windows)]
pub const POLICY_SUBKEY: &str = r"SOFTWARE\NDI";

/// One registry value found under [`POLICY_SUBKEY`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PolicyValue {
    /// Key path relative to `HKEY_LOCAL_MACHINE`, e.g. `SOFTWARE\NDI\groups`.
    pub key_path: String,
    /// Registry value name. The default value is an empty string.
    pub name: String,
    /// Registry value type name, e.g. `REG_SZ` or `REG_DWORD`.
    pub kind: &'static str,
    /// Value formatted for display. Secret-like names are replaced with `(hidden)`.
    pub data: String,
}

/// Everything read from the policy key, plus any per-value or per-subkey errors.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PolicyReport {
    pub values: Vec<PolicyValue>,
    pub errors: Vec<String>,
}

/// Result of the read-only policy lookup.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(windows), allow(dead_code))]
pub enum PolicySnapshot {
    /// Not running on Windows; no policy section is meaningful.
    // Constructed by the non-Windows `read_policy_snapshot` only.
    #[allow(dead_code)]
    NotApplicable,
    /// `HKLM\SOFTWARE\NDI` does not exist.
    NotPresent,
    /// The key was read. It may still contain no values.
    Available(PolicyReport),
    /// The root key could not be opened (for example, access denied).
    Error(String),
}

/// Read the policy overrides. Never writes to the registry.
#[cfg(windows)]
pub fn read_policy_snapshot() -> PolicySnapshot {
    use winreg::RegKey;
    use winreg::enums::HKEY_LOCAL_MACHINE;

    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    // `open_subkey` opens with KEY_READ only.
    match hklm.open_subkey(POLICY_SUBKEY) {
        Ok(key) => {
            let mut report = PolicyReport::default();
            collect_values(&key, POLICY_SUBKEY, &mut report);
            report.values.sort_by(|a, b| {
                a.key_path
                    .to_ascii_lowercase()
                    .cmp(&b.key_path.to_ascii_lowercase())
                    .then_with(|| {
                        a.name
                            .to_ascii_lowercase()
                            .cmp(&b.name.to_ascii_lowercase())
                    })
            });
            PolicySnapshot::Available(report)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => PolicySnapshot::NotPresent,
        Err(error) => PolicySnapshot::Error(error.to_string()),
    }
}

/// On non-Windows platforms the Windows management policy is not applicable.
#[cfg(not(windows))]
pub fn read_policy_snapshot() -> PolicySnapshot {
    PolicySnapshot::NotApplicable
}

#[cfg(windows)]
fn collect_values(key: &winreg::RegKey, key_path: &str, report: &mut PolicyReport) {
    for entry in key.enum_values() {
        match entry {
            Ok((name, raw)) => {
                let data = if is_secret_key(&name) {
                    REDACTED.to_string()
                } else {
                    format_reg_value(&raw)
                };
                report.values.push(PolicyValue {
                    key_path: key_path.to_string(),
                    name,
                    kind: kind_name(&raw.vtype),
                    data,
                });
            }
            Err(error) => report.errors.push(format!("HKLM\\{key_path}: {error}")),
        }
    }
    for entry in key.enum_keys() {
        match entry {
            Ok(name) => {
                let child_path = format!("{key_path}\\{name}");
                // Still read-only: open_subkey uses KEY_READ.
                match key.open_subkey(&name) {
                    Ok(child) => collect_values(&child, &child_path, report),
                    Err(error) => report.errors.push(format!("HKLM\\{child_path}: {error}")),
                }
            }
            Err(error) => report.errors.push(format!("HKLM\\{key_path}: {error}")),
        }
    }
}

#[cfg(windows)]
use winreg::RegValue;
#[cfg(windows)]
use winreg::enums::*;

#[cfg(windows)]
fn kind_name(vtype: &RegType) -> &'static str {
    match vtype {
        REG_NONE => "REG_NONE",
        REG_SZ => "REG_SZ",
        REG_EXPAND_SZ => "REG_EXPAND_SZ",
        REG_BINARY => "REG_BINARY",
        REG_DWORD => "REG_DWORD",
        REG_DWORD_BIG_ENDIAN => "REG_DWORD_BIG_ENDIAN",
        REG_LINK => "REG_LINK",
        REG_MULTI_SZ => "REG_MULTI_SZ",
        REG_RESOURCE_LIST => "REG_RESOURCE_LIST",
        REG_FULL_RESOURCE_DESCRIPTOR => "REG_FULL_RESOURCE_DESCRIPTOR",
        REG_RESOURCE_REQUIREMENTS_LIST => "REG_RESOURCE_REQUIREMENTS_LIST",
        REG_QWORD => "REG_QWORD",
    }
}

/// Render a raw registry value as display text (never as an instruction to write).
#[cfg(windows)]
fn format_reg_value(raw: &RegValue) -> String {
    match &raw.vtype {
        REG_SZ | REG_EXPAND_SZ | REG_LINK => decode_utf16(&raw.bytes),
        REG_MULTI_SZ => decode_multi_sz(&raw.bytes),
        REG_DWORD => match <[u8; 4]>::try_from(raw.bytes.as_slice()) {
            Ok(bytes) => u32::from_le_bytes(bytes).to_string(),
            Err(_) => hex_bytes(&raw.bytes),
        },
        REG_DWORD_BIG_ENDIAN => match <[u8; 4]>::try_from(raw.bytes.as_slice()) {
            Ok(bytes) => u32::from_be_bytes(bytes).to_string(),
            Err(_) => hex_bytes(&raw.bytes),
        },
        REG_QWORD => match <[u8; 8]>::try_from(raw.bytes.as_slice()) {
            Ok(bytes) => u64::from_le_bytes(bytes).to_string(),
            Err(_) => hex_bytes(&raw.bytes),
        },
        REG_NONE => "(none)".to_string(),
        REG_BINARY => hex_bytes(&raw.bytes),
        _ => hex_bytes(&raw.bytes),
    }
}

#[cfg(windows)]
fn utf16_units(bytes: &[u8]) -> Vec<u16> {
    bytes
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect()
}

#[cfg(windows)]
fn decode_utf16(bytes: &[u8]) -> String {
    let units = utf16_units(bytes);
    let end = units
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(units.len());
    String::from_utf16_lossy(&units[..end])
}

#[cfg(windows)]
fn decode_multi_sz(bytes: &[u8]) -> String {
    let units = utf16_units(bytes);
    let parts: Vec<String> = units
        .split(|unit| *unit == 0)
        .filter(|part| !part.is_empty())
        .map(String::from_utf16_lossy)
        .collect();
    parts.join(", ")
}

#[cfg(windows)]
const MAX_HEX_BYTES: usize = 256;

#[cfg(windows)]
fn hex_bytes(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return "(empty)".to_string();
    }
    let shown = &bytes[..bytes.len().min(MAX_HEX_BYTES)];
    let mut text = shown
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<Vec<_>>()
        .join(" ");
    if bytes.len() > MAX_HEX_BYTES {
        text.push_str(&format!(" … (+{} bytes)", bytes.len() - MAX_HEX_BYTES));
    }
    text
}

#[cfg(all(test, not(windows)))]
mod tests {
    use super::*;

    #[test]
    fn policy_is_not_applicable_off_windows() {
        assert_eq!(read_policy_snapshot(), PolicySnapshot::NotApplicable);
    }
}

#[cfg(all(test, windows))]
mod windows_tests {
    use super::*;

    fn raw(bytes: &[u8], vtype: RegType) -> RegValue {
        RegValue {
            bytes: bytes.to_vec(),
            vtype,
        }
    }

    fn utf16_terminated(text: &str) -> Vec<u8> {
        text.encode_utf16()
            .chain(std::iter::once(0))
            .flat_map(u16::to_le_bytes)
            .collect()
    }

    #[test]
    fn formats_common_registry_types() {
        assert_eq!(
            format_reg_value(&raw(&utf16_terminated("hello"), REG_SZ)),
            "hello"
        );
        assert_eq!(
            format_reg_value(&raw(&utf16_terminated(r"C:\NDI"), REG_EXPAND_SZ)),
            r"C:\NDI"
        );
        assert_eq!(
            format_reg_value(&raw(&42u32.to_le_bytes(), REG_DWORD)),
            "42"
        );
        assert_eq!(
            format_reg_value(&raw(&42u64.to_le_bytes(), REG_QWORD)),
            "42"
        );
        assert_eq!(
            format_reg_value(&raw(&[1, 2, 0xff], REG_BINARY)),
            "01 02 ff"
        );
        assert_eq!(format_reg_value(&raw(&[], REG_NONE)), "(none)");
        // Malformed byte lengths fall back to hex instead of panicking.
        assert_eq!(format_reg_value(&raw(&[1, 2], REG_DWORD)), "01 02");
    }

    #[test]
    fn formats_multi_sz_as_a_list() {
        let mut bytes = Vec::new();
        for part in ["alpha", "beta"] {
            bytes.extend(utf16_terminated(part));
        }
        bytes.extend([0, 0]);
        assert_eq!(format_reg_value(&raw(&bytes, REG_MULTI_SZ)), "alpha, beta");
    }

    #[test]
    fn registry_type_names_are_stable() {
        assert_eq!(kind_name(&REG_SZ), "REG_SZ");
        assert_eq!(kind_name(&REG_DWORD), "REG_DWORD");
        assert_eq!(kind_name(&REG_QWORD), "REG_QWORD");
        assert_eq!(kind_name(&REG_MULTI_SZ), "REG_MULTI_SZ");
        assert_eq!(kind_name(&REG_BINARY), "REG_BINARY");
    }

    #[test]
    fn reading_the_policy_key_does_not_panic() {
        // Reads whatever exists under HKLM\SOFTWARE\NDI on this machine, if anything.
        let snapshot = read_policy_snapshot();
        assert!(!matches!(snapshot, PolicySnapshot::NotApplicable));
    }
}
