#![deny(unsafe_op_in_unsafe_fn)]

use object::{Object, ObjectSection};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
};
use thiserror::Error;

#[cfg(windows)]
pub mod protocol;
pub mod transaction;

pub const SUPPORTED_SHA256: &str =
    "403d4413725643ce8a05879180deb5cec1501060a6d110c1e70884315bac4c8f";
pub const YAMAHA_VENDOR_ID: u16 = 0x0499;
pub const ZG01_PRODUCT_ID: u16 = 0x1513;
pub const PARAMETER_COUNT: usize = 0x356;

const IMAGE_BASE: u64 = 0x0000_0001_8000_0000;
const PARAMETER_TABLE_VA: u64 = 0x0000_0001_8002_b450;

#[derive(Debug, Error)]
pub enum ZgError {
    #[error("ZG01 transport: {0}")]
    Transport(String),
    #[error("ZG01 protocol: {0}")]
    Protocol(String),
    #[error("cannot read {path}: {source}")]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("unsupported MemAPI_ZG01.dll fingerprint: expected {expected}, got {actual}")]
    UnsupportedBinary {
        expected: &'static str,
        actual: String,
    },
    #[error("invalid PE image: {0}")]
    InvalidPe(String),
    #[error("parameter table is outside the PE image")]
    MissingParameterTable,
    #[error("parameter {0} is not present in the supported catalogue")]
    UnknownParameter(u16),
    #[error("value {value} is outside {minimum}..={maximum} for parameter {id}")]
    ValueOutOfRange {
        id: u16,
        value: u32,
        minimum: u32,
        maximum: u32,
    },
    #[error("ZG01 API call {operation} failed with HRESULT 0x{code:08x}")]
    Api { operation: &'static str, code: u32 },
    #[error("ZG01 management is available only on Windows")]
    UnsupportedPlatform,
    #[error("cannot load ZG01 API: {0}")]
    Load(String),
    #[error("ZG01 API returned an invalid object")]
    InvalidObject,
    #[error("ZG01 is not connected or the requested device value is not synchronized")]
    NotReady,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum ValueKind {
    Boolean,
    Scalar,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Parameter {
    pub id: u16,
    pub name: String,
    pub group: String,
    pub minimum: u32,
    pub maximum: u32,
    pub default: u32,
    pub kind: ValueKind,
}

#[derive(Clone, Debug)]
pub struct Inspection {
    pub path: PathBuf,
    pub sha256: String,
    pub parameters: Vec<Parameter>,
}

impl Inspection {
    pub fn parameter(&self, id: u16) -> Option<&Parameter> {
        self.parameters.iter().find(|parameter| parameter.id == id)
    }
}

pub fn inspect(path: impl AsRef<Path>) -> Result<Inspection, ZgError> {
    let path = path.as_ref();
    let bytes = fs::read(path).map_err(|source| ZgError::Read {
        path: path.to_path_buf(),
        source,
    })?;
    let sha256 = format!("{:x}", Sha256::digest(&bytes));
    if sha256 != SUPPORTED_SHA256 {
        return Err(ZgError::UnsupportedBinary {
            expected: SUPPORTED_SHA256,
            actual: sha256,
        });
    }
    let parameters = parse_catalogue(&bytes)?;
    Ok(Inspection {
        path: path.to_path_buf(),
        sha256,
        parameters,
    })
}

fn parse_catalogue(bytes: &[u8]) -> Result<Vec<Parameter>, ZgError> {
    let file = object::File::parse(bytes).map_err(|error| ZgError::InvalidPe(error.to_string()))?;
    let table = va_to_offset(&file, PARAMETER_TABLE_VA).ok_or(ZgError::MissingParameterTable)?;
    let mut parameters = Vec::new();
    for id in 0..PARAMETER_COUNT {
        let pointer_at = table + id * 8;
        let descriptor_va = read_u64(bytes, pointer_at).ok_or(ZgError::MissingParameterTable)?;
        if descriptor_va == 0 {
            continue;
        }
        let Some(descriptor) = va_to_offset(&file, descriptor_va) else {
            continue;
        };
        let Some(name_va) = read_u64(bytes, descriptor + 0x30) else {
            continue;
        };
        if name_va == 0 {
            continue;
        }
        let Some(name_at) = va_to_offset(&file, name_va) else {
            continue;
        };
        let Some(name) = read_c_string(bytes, name_at) else {
            continue;
        };
        let maximum = read_u32(bytes, descriptor + 0x18).unwrap_or(0);
        let minimum = read_u32(bytes, descriptor + 0x1c).unwrap_or(0);
        let default = read_u32(bytes, descriptor + 0x20).unwrap_or(0);
        parameters.push(Parameter {
            id: id as u16,
            group: parameter_group(&name).to_owned(),
            kind: if minimum == 0 && maximum == 1 {
                ValueKind::Boolean
            } else {
                ValueKind::Scalar
            },
            name,
            minimum,
            maximum,
            default,
        });
    }
    if parameters.len() < 700 {
        return Err(ZgError::InvalidPe(format!(
            "catalogue yielded only {} named parameters",
            parameters.len()
        )));
    }
    Ok(parameters)
}

fn va_to_offset(file: &object::File<'_>, va: u64) -> Option<usize> {
    let relative = va.checked_sub(IMAGE_BASE)?;
    file.sections().find_map(|section| {
        let section_address = section.address();
        let matches = |address: u64| {
            let delta = relative.checked_sub(address)?;
            let (file_offset, file_size) = section.file_range()?;
            (delta < file_size).then_some((file_offset + delta) as usize)
        };
        matches(section_address).or_else(|| matches(section_address.saturating_sub(IMAGE_BASE)))
    })
}

fn read_u64(bytes: &[u8], offset: usize) -> Option<u64> {
    Some(u64::from_le_bytes(
        bytes.get(offset..offset + 8)?.try_into().ok()?,
    ))
}

fn read_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(offset..offset + 4)?.try_into().ok()?,
    ))
}

fn read_c_string(bytes: &[u8], offset: usize) -> Option<String> {
    let rest = bytes.get(offset..)?;
    let end = rest.iter().position(|byte| *byte == 0)?;
    let text = std::str::from_utf8(&rest[..end]).ok()?;
    (!text.is_empty()).then(|| text.to_owned())
}

fn parameter_group(name: &str) -> &str {
    for prefix in ["Mic", "Game", "Voice", "Monitor", "Streaming", "HDMI"] {
        if name.starts_with(prefix) {
            return prefix;
        }
    }
    "System"
}

#[cfg(windows)]
pub mod bulk;
#[cfg(windows)]
mod live;

#[cfg(windows)]
pub use live::{Session, SessionState};

#[cfg(not(windows))]
pub struct Session;

#[cfg(not(windows))]
impl Session {
    pub fn connect(_path: impl AsRef<Path>) -> Result<Self, ZgError> {
        Err(ZgError::UnsupportedPlatform)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parameter_groups_are_stable() {
        assert_eq!(parameter_group("MicEqV21F"), "Mic");
        assert_eq!(parameter_group("GameFxOnf"), "Game");
        assert_eq!(parameter_group("CurrentScene"), "System");
    }

    #[test]
    fn supported_identity_is_the_zg01() {
        assert_eq!(YAMAHA_VENDOR_ID, 0x0499);
        assert_eq!(ZG01_PRODUCT_ID, 0x1513);
        assert_eq!(PARAMETER_COUNT, 854);
    }
}
