//! Version-locked parameter codec. Hardware I/O belongs to the session actor.
//! Inbound MIDI is decoded with bounded Rust code rather than passed to the
//! vendor's unchecked pointer parser. Generating bytes never sends them.
use super::{Inspection, Parameter, ZgError, inspect};
use libloading::Library;
use std::{ffi::c_void, mem, path::Path, ptr::NonNull};

const MODEL_PROTOCOL_IID: [u8; 16] = [
    0x2a, 0x0d, 0xa1, 0xfb, 0x14, 0xdd, 0x9b, 0x42, 0xac, 0xb3, 0xc6, 0x40, 0x45, 0x48, 0x67, 0x82,
];
const MAX_FRAME: usize = 2 * 1024 * 1024;

type QueryApi = unsafe extern "system" fn(*mut *mut c_void) -> u8;
type QueryInterface = unsafe extern "system" fn(*mut c_void, *const u8, *mut *mut c_void) -> i32;
type Release = unsafe extern "system" fn(*mut c_void) -> u32;
type Generate = unsafe extern "system" fn(
    *mut c_void,
    *mut *mut c_void,
    *mut u32,
    u16,
    *const u8,
    u32,
) -> usize;
type ReadValue = unsafe extern "system" fn(*mut c_void, u16, u16, *mut u32, u16) -> i32;
type WriteValue = unsafe extern "system" fn(*mut c_void, u16, u16, u32, u16, u16, u8) -> i32;
type BankCount = unsafe extern "system" fn(*mut c_void, u16, *mut u16) -> i32;
type ImportScene = unsafe extern "system" fn(*mut c_void, *const u8, u32, i32) -> i32;

#[link(name = "ole32")]
unsafe extern "system" {
    fn CoTaskMemFree(memory: *mut c_void);
}

struct ComPointer(NonNull<c_void>);
impl Drop for ComPointer {
    fn drop(&mut self) {
        // Objects and their version-locked vtables remain in the retained DLL.
        if let Ok(release) = unsafe { slot::<Release>(self.0, 2) } {
            unsafe {
                release(self.0.as_ptr());
            }
        }
    }
}

pub struct Protocol {
    // Release the codec before its owner and unload the DLL last.
    codec: ComPointer,
    object: ComPointer,
    inspection: Inspection,
    _library: Library,
}

#[derive(Clone, Debug, PartialEq)]
pub enum DecodedEvent {
    Parameter {
        id: u16,
        index: u16,
        element: u16,
        value: u32,
        flags: u16,
    },
    Bulk {
        message_id: u32,
        index: u16,
        payload: Vec<u8>,
    },
    Other {
        message_id: u32,
        code: u32,
    },
}

impl Protocol {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, ZgError> {
        let inspection = inspect(path.as_ref())?;
        // The complete file hash is checked before invoking this exact ABI.
        unsafe {
            let library =
                Library::new(path.as_ref()).map_err(|error| ZgError::Load(error.to_string()))?;
            let query: QueryApi = *library
                .get(b"queryMemAPI\0")
                .map_err(|error| ZgError::Load(error.to_string()))?;
            let mut raw = std::ptr::null_mut();
            if query(&mut raw) == 0 {
                return Err(ZgError::InvalidObject);
            }
            let object = ComPointer(NonNull::new(raw).ok_or(ZgError::InvalidObject)?);
            let query_interface: QueryInterface = slot(object.0, 0)?;
            let mut raw_codec = std::ptr::null_mut();
            check(
                "query IModelProtocol",
                query_interface(
                    object.0.as_ptr(),
                    MODEL_PROTOCOL_IID.as_ptr(),
                    &mut raw_codec,
                ),
            )?;
            let codec = ComPointer(NonNull::new(raw_codec).ok_or(ZgError::InvalidObject)?);
            Ok(Self {
                codec,
                object,
                inspection,
                _library: library,
            })
        }
    }

    pub fn parameters(&self) -> &[Parameter] {
        &self.inspection.parameters
    }

    pub fn bank_count(&self, id: u16) -> Result<u16, ZgError> {
        self.parameter(id)?;
        let function: BankCount = unsafe { slot(self.object.0, 13)? };
        let mut count = 0;
        let result = unsafe { function(self.object.0.as_ptr(), id, &mut count) };
        if result != 0 || !(1..=32).contains(&count) {
            return Err(protocol_error("invalid parameter bank metadata"));
        }
        Ok(count)
    }

    pub fn read_local_indexed(&self, id: u16, index: u16) -> Result<u32, ZgError> {
        self.validate_index(id, index)?;
        let function: ReadValue = unsafe { slot(self.object.0, 4)? };
        let mut value = 0;
        check("read local cache", unsafe {
            function(self.object.0.as_ptr(), id, index, &mut value, 0)
        })?;
        Ok(value)
    }

    /// Updates only this process's cache, with no fake AsyncHandler or device send.
    pub fn write_local_indexed(&self, id: u16, index: u16, value: u32) -> Result<(), ZgError> {
        self.validate_value(id, index, value)?;
        let function: WriteValue = unsafe { slot(self.object.0, 5)? };
        check("update local cache", unsafe {
            function(self.object.0.as_ptr(), id, index, value, 0, 0, 0)
        })
    }

    pub fn parameter_request(&self, id: u16, index: u16) -> Result<Vec<u8>, ZgError> {
        self.validate_index(id, index)?;
        self.generate(0x10a, &change_record(id, index, 0))
    }

    pub fn parameter_write(&self, id: u16, index: u16, value: u32) -> Result<Vec<u8>, ZgError> {
        self.validate_value(id, index, value)?;
        self.generate(0x100, &change_record(id, index, value))
    }

    /// The established zero-payload messages and typed parameter records only.
    /// Returned frames are not sent by this object.
    pub fn generate(&self, message: u16, payload: &[u8]) -> Result<Vec<u8>, ZgError> {
        match message {
            0x100 | 0x10a => {
                if payload.len() != 16 {
                    return Err(protocol_error("parameter record must contain 16 bytes"));
                }
                let id = u16::from_le_bytes([payload[0], payload[1]]);
                let index = u16::from_le_bytes([payload[2], payload[3]]);
                self.validate_index(id, index)?;
                if payload[4..8]
                    .iter()
                    .chain(&payload[12..])
                    .any(|&byte| byte != 0)
                {
                    return Err(protocol_error("unsupported parameter element or flags"));
                }
                if message == 0x100 {
                    self.validate_value(
                        id,
                        index,
                        u32::from_le_bytes(payload[8..12].try_into().unwrap()),
                    )?;
                }
            }
            0x101 | 0x103 | 0x104 | 0x105 | 0x106 | 0x108 | 0x109 | 0x10c | 0x111 | 0x118
            | 0x121 | 0x122
                if payload.is_empty() => {}
            _ => return Err(protocol_error("unsupported native message or payload")),
        }
        let function: Generate = unsafe { slot(self.codec.0, 5)? };
        let mut output = std::ptr::null_mut();
        let mut length = 0;
        // This legacy implementation's return register is not a reliable bool;
        // the output pointer/size and the complete frame are validated instead.
        unsafe {
            function(
                self.codec.0.as_ptr(),
                &mut output,
                &mut length,
                message,
                if payload.is_empty() {
                    std::ptr::null()
                } else {
                    payload.as_ptr()
                },
                payload.len() as u32,
            );
        }
        let allocation = TaskAllocation(output);
        if allocation.0.is_null() || length == 0 || length as usize > MAX_FRAME {
            return Err(protocol_error("native codec returned no bounded frame"));
        }
        let frame =
            unsafe { std::slice::from_raw_parts(allocation.0.cast::<u8>(), length as usize) }
                .to_vec();
        frame_bounds(&frame)?;
        Ok(frame)
    }

    pub fn parse(&self, frame: &[u8]) -> Result<DecodedEvent, ZgError> {
        parse_frame(frame)
    }

    /// Loads a received scene into local memory only. It does not send or save.
    pub fn import_current_scene(&self, data: &[u8]) -> Result<(), ZgError> {
        self.import(data, 22)
    }
    pub fn import_all(&self, data: &[u8]) -> Result<(), ZgError> {
        self.import(data, 6)
    }

    fn import(&self, data: &[u8], index: usize) -> Result<(), ZgError> {
        if data.is_empty() || data.len() > MAX_FRAME {
            return Err(protocol_error("invalid scene size"));
        }
        let function: ImportScene = unsafe { slot(self.object.0, index)? };
        check("import received local scene", unsafe {
            function(self.object.0.as_ptr(), data.as_ptr(), data.len() as u32, 0)
        })
    }

    fn parameter(&self, id: u16) -> Result<&Parameter, ZgError> {
        self.inspection
            .parameter(id)
            .ok_or(ZgError::UnknownParameter(id))
    }

    fn validate_index(&self, id: u16, index: u16) -> Result<(), ZgError> {
        if index >= self.bank_count(id)? {
            return Err(protocol_error("parameter bank index is out of range"));
        }
        Ok(())
    }

    fn validate_value(&self, id: u16, index: u16, value: u32) -> Result<(), ZgError> {
        self.validate_index(id, index)?;
        let p = self.parameter(id)?;
        if value < p.minimum || value > p.maximum {
            return Err(ZgError::ValueOutOfRange {
                id,
                value,
                minimum: p.minimum,
                maximum: p.maximum,
            });
        }
        Ok(())
    }
}

pub fn change_record(id: u16, index: u16, value: u32) -> [u8; 16] {
    let mut data = [0; 16];
    data[..2].copy_from_slice(&id.to_le_bytes());
    data[2..4].copy_from_slice(&index.to_le_bytes());
    data[8..12].copy_from_slice(&value.to_le_bytes());
    data
}

pub fn parse_frame(frame: &[u8]) -> Result<DecodedEvent, ZgError> {
    frame_bounds(frame)?;
    let mode = frame[2] & 0xf0;
    if matches!(mode, 0x10 | 0x30) && frame.get(3..5) == Some(&[0x3e, 0x14]) {
        let body = &frame[5..frame.len() - 1];
        if body.first() == Some(&1) {
            let subtype = *body
                .get(1)
                .ok_or_else(|| protocol_error("short parameter frame"))?;
            let extra = usize::from(subtype == 2) * 3;
            if !matches!(subtype, 1..=3) || body.len() != 13 + extra {
                return Err(protocol_error("invalid parameter response size"));
            }
            let id = narrow16(read7(&body[2..5])?)?;
            let index = narrow16(read7(&body[5..8])?)?;
            let element = if extra == 0 {
                0
            } else {
                narrow16(read7(&body[8..11])?)?
            };
            let value = read7(&body[8 + extra..13 + extra])?;
            return Ok(DecodedEvent::Parameter {
                id,
                index,
                element,
                value,
                flags: if subtype == 3 { 4 } else { 0 },
            });
        }
        if body.len() >= 3 && body[..2] == [3, 2] {
            return Ok(DecodedEvent::Other {
                message_id: match body[2] {
                    1 => 0x20d,
                    4 => 0x20e,
                    5 => 0x20f,
                    _ => 0,
                },
                code: if body.len() >= 6 {
                    read7(&body[3..6])?
                } else {
                    0
                },
            });
        }
        return Ok(DecodedEvent::Other {
            message_id: 0,
            code: body.first().copied().unwrap_or(0) as u32,
        });
    }
    if !matches!(mode, 0 | 0x40) || frame[3] != 0x3e {
        return Err(protocol_error("unrecognized ZG frame"));
    }
    let digits = if mode == 0 { 2 } else { 5 };
    let header = 5 + digits;
    if frame.len() < header + 2 || frame[header - 1] != 0x14 {
        return Err(protocol_error("invalid bulk model header"));
    }
    let declared = read7(&frame[4..4 + digits])? as usize;
    if declared + header + 2 != frame.len() {
        return Err(protocol_error("bulk size does not match header"));
    }
    if frame[header..frame.len() - 1]
        .iter()
        .fold(0u8, |sum, byte| sum.wrapping_add(*byte))
        & 0x7f
        != 0
    {
        return Err(protocol_error("bulk checksum mismatch"));
    }
    let body = &frame[header..frame.len() - 2];
    if body.len() < 7 || body[0] != 1 || !matches!(body[1], 1 | 2) {
        return Err(protocol_error("unsupported bulk category"));
    }
    let banked = body[1] == 2;
    let prefix = if banked { 3 } else { 2 };
    if body.len() < prefix + 5 {
        return Err(protocol_error("truncated bulk command"));
    }
    let command = read7(&body[prefix..prefix + 5])?;
    let encoded = &body[prefix + 5..];
    if !encoded.len().is_multiple_of(8) {
        return Err(protocol_error("invalid 7-bit bulk packing"));
    }
    let message_id = match (banked, command) {
        (false, 1) => 0x204,
        (false, 2) => 0x203,
        (false, 3) => 0x202,
        (true, 1) => 0x20c,
        (true, 2) => 0x20b,
        (true, 3) => 0x20a,
        _ => return Err(protocol_error("unsupported bulk command")),
    };
    let mut payload = Vec::with_capacity(encoded.len() / 8 * 7);
    for group in encoded.as_chunks::<8>().0 {
        for (i, &value) in group[..7].iter().enumerate() {
            payload.push(value | (((group[7] >> (6 - i)) & 1) << 7));
        }
    }
    Ok(DecodedEvent::Bulk {
        message_id,
        index: if banked { body[2] as u16 } else { 0 },
        payload,
    })
}

fn frame_bounds(frame: &[u8]) -> Result<(), ZgError> {
    if !(6..=MAX_FRAME).contains(&frame.len())
        || frame[..2] != [0xf0, 0x43]
        || frame.last() != Some(&0xf7)
        || frame[1..frame.len() - 1].iter().any(|&byte| byte >= 0x80)
    {
        return Err(protocol_error("invalid bounded Yamaha SysEx frame"));
    }
    Ok(())
}

fn read7(bytes: &[u8]) -> Result<u32, ZgError> {
    let mut value = 0u64;
    for &byte in bytes {
        value = (value << 7) | u64::from(byte);
    }
    u32::try_from(value).map_err(|_| protocol_error("7-bit value exceeds 32 bits"))
}
fn narrow16(value: u32) -> Result<u16, ZgError> {
    u16::try_from(value).map_err(|_| protocol_error("parameter identifier exceeds 16 bits"))
}
fn protocol_error(message: &str) -> ZgError {
    ZgError::Protocol(message.into())
}
fn check(operation: &'static str, result: i32) -> Result<(), ZgError> {
    if result < 0 {
        Err(ZgError::Api {
            operation,
            code: result as u32,
        })
    } else {
        Ok(())
    }
}
struct TaskAllocation(*mut c_void);
impl Drop for TaskAllocation {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                CoTaskMemFree(self.0);
            }
        }
    }
}
unsafe fn slot<T: Copy>(object: NonNull<c_void>, index: usize) -> Result<T, ZgError> {
    let table = unsafe { *(object.as_ptr() as *const *const *const c_void) };
    if table.is_null() || mem::size_of::<T>() != mem::size_of::<*const c_void>() {
        return Err(ZgError::InvalidObject);
    }
    let pointer = unsafe { *table.add(index) };
    if pointer.is_null() {
        return Err(ZgError::InvalidObject);
    }
    Ok(unsafe { mem::transmute_copy(&pointer) })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires MIXDOCK_ZG_TEST_DLL; codec/cache only, no hardware I/O"]
    fn supported_native_codec_and_indexed_cache_match_observed_wire_layout() {
        let path = std::env::var_os("MIXDOCK_ZG_TEST_DLL").expect("set the supported DLL path");
        let codec = Protocol::open(path).unwrap();
        assert_eq!(codec.bank_count(40).unwrap(), 1);
        println!(
            "voice banks={}, game banks={}",
            codec.bank_count(47).unwrap(),
            codec.bank_count(116).unwrap()
        );
        let request = codec.parameter_request(40, 0).unwrap();
        assert_eq!(
            request,
            [0xf0, 0x43, 0x30, 0x3e, 0x14, 1, 1, 0, 0, 40, 0, 0, 0, 0xf7]
        );
        let write = codec.parameter_write(40, 0, 104).unwrap();
        assert_eq!(
            write,
            [
                0xf0, 0x43, 0x10, 0x3e, 0x14, 1, 1, 0, 0, 40, 0, 0, 0, 0, 0, 0, 0, 104, 0xf7
            ]
        );
        assert!(matches!(
            codec.parse(&write).unwrap(),
            DecodedEvent::Parameter {
                id: 40,
                index: 0,
                value: 104,
                ..
            }
        ));
        let original = codec.read_local_indexed(40, 0).unwrap();
        codec.write_local_indexed(40, 0, 104).unwrap();
        assert_eq!(codec.read_local_indexed(40, 0).unwrap(), 104);
        codec.write_local_indexed(40, 0, original).unwrap();
        assert!(codec.parameter_request(47, 0xffff).is_err());
        assert!(codec.parameter_write(40, 0, 128).is_err());
        assert_eq!(
            codec.generate(0x103, &[]).unwrap(),
            [0xf0, 0x43, 0x20, 0x3e, 0x14, 1, 1, 0, 0, 0, 0, 1, 0xf7]
        );
    }
    #[test]
    fn real_parameter_wire_layout_and_targeted_bank_are_preserved() {
        let frame = [
            0xf0, 0x43, 0x10, 0x3e, 0x14, 1, 1, 0, 0, 40, 0, 0, 0, 0, 0, 0, 0, 103, 0xf7,
        ];
        assert_eq!(
            parse_frame(&frame).unwrap(),
            DecodedEvent::Parameter {
                id: 40,
                index: 0,
                element: 0,
                value: 103,
                flags: 0
            }
        );
        let mut banked = frame;
        banked[12] = 2;
        assert!(matches!(
            parse_frame(&banked).unwrap(),
            DecodedEvent::Parameter { index: 2, .. }
        ));
        for end in 0..frame.len() {
            assert!(parse_frame(&frame[..end]).is_err());
        }
        let mut overflow = frame;
        overflow[13] = 0x10;
        assert!(parse_frame(&overflow).is_err());
    }
    #[test]
    fn bulk_checksum_length_and_full_eight_bit_data_are_validated() {
        let data = [0x80, 1, 0xff, 3, 4, 5, 0xfe];
        let mut frame = vec![0xf0, 0x43, 0, 0x3e, 0, 15, 0x14, 1, 1, 0, 0, 0, 0, 1];
        let mut high = 0;
        for (i, &byte) in data.iter().enumerate() {
            frame.push(byte & 0x7f);
            high |= (byte >> 7) << (6 - i);
        }
        frame.push(high);
        let checksum = frame[7..]
            .iter()
            .fold(0u8, |sum, b| sum.wrapping_add(*b))
            .wrapping_neg()
            & 0x7f;
        frame.extend([checksum, 0xf7]);
        assert_eq!(
            parse_frame(&frame).unwrap(),
            DecodedEvent::Bulk {
                message_id: 0x204,
                index: 0,
                payload: data.to_vec()
            }
        );
        frame[15] ^= 1;
        assert!(parse_frame(&frame).is_err());
        frame[15] ^= 1;
        frame[5] -= 1;
        assert!(parse_frame(&frame).is_err());
    }
}
