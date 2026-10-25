//! Yamaha USB bulk control transport. Only the fingerprinted installed driver
//! library is accepted; its borrowed callbacks are copied into a bounded queue.
use crate::{YAMAHA_VENDOR_ID, ZG01_PRODUCT_ID, ZgError};
use libloading::Library;
use sha2::{Digest, Sha256};
use std::{
    ffi::c_void,
    mem,
    path::PathBuf,
    ptr::NonNull,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    time::{Duration, Instant},
};

const DRIVER_SHA: &str = "b5dfe594384c71d0baeac5edab4992f48058a7d07e970070a0e59df134d21428";
const DEVICE_BYTES: usize = 0x61c;
const MAX_PACKET: usize = 65536;
const MAX_FRAME: usize = 512 * 1024;
const CLASS_ID: [u8; 16] = [
    0xd1, 0xf5, 0x9c, 0x90, 0x3f, 0x59, 0x19, 0x49, 0xa9, 0xea, 0x9b, 0x4e, 0x1c, 0x0a, 0x9d, 0x84,
];
const ROOT_ID: [u8; 16] = [
    0x18, 0xf0, 0x3f, 0xec, 0x3a, 0x84, 0x2d, 0x49, 0xbe, 0xea, 0x6c, 0x4e, 0x8c, 0x04, 0x7f, 0x2e,
];
const FACTORY_ID: [u8; 16] = [1, 0, 0, 0, 0, 0, 0, 0, 0xc0, 0, 0, 0, 0, 0, 0, 0x46];
const UNKNOWN_ID: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 0xc0, 0, 0, 0, 0, 0, 0, 0x46];

#[link(name = "ole32")]
unsafe extern "system" {
    fn CoInitializeEx(reserved: *mut c_void, flags: u32) -> i32;
    fn CoUninitialize();
    fn CoTaskMemFree(pointer: *mut c_void);
}
type GetClass = unsafe extern "system" fn(*const u8, *const u8, *mut *mut c_void) -> i32;
type Create =
    unsafe extern "system" fn(*mut c_void, *mut c_void, *const u8, *mut *mut c_void) -> i32;
type Release = unsafe extern "system" fn(*mut c_void) -> u32;
type Enumerate = unsafe extern "system" fn(*mut c_void, *mut DeviceList) -> i32;
type GetObject = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32;
type CountPorts = unsafe extern "system" fn(*mut c_void, *mut u32) -> i32;
type Subscribe = unsafe extern "system" fn(*mut c_void, u32, *mut Observer) -> i32;
type Transfer = unsafe extern "system" fn(*mut c_void, i32, u32, *const u8, usize) -> i32;

#[repr(C)]
struct DeviceList {
    count: u32,
    data: *mut u8,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct BorrowedData {
    size: u32,
    data: *const u8,
}

struct ComPointer(NonNull<c_void>);
impl Drop for ComPointer {
    fn drop(&mut self) {
        if let Ok(release) = unsafe { slot::<Release>(self.0, 2) } {
            unsafe {
                release(self.0.as_ptr());
            }
        }
    }
}
struct Apartment(bool);
impl Apartment {
    fn new() -> Result<Self, ZgError> {
        let result = unsafe { CoInitializeEx(std::ptr::null_mut(), 0) };
        if result == 0x80010106u32 as i32 {
            return Ok(Self(false));
        }
        check("initialize USB control apartment", result)?;
        Ok(Self(true))
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        if self.0 {
            unsafe {
                CoUninitialize();
            }
        }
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

#[repr(C)]
struct ObserverVtable {
    query: unsafe extern "system" fn(*mut Observer, *const u8, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut Observer) -> u32,
    release: unsafe extern "system" fn(*mut Observer) -> u32,
    notify: unsafe extern "system" fn(*mut Observer, *mut c_void, u32, usize, usize) -> i32,
}
static OBSERVER_VTABLE: ObserverVtable = ObserverVtable {
    query: observer_query,
    add_ref: observer_add_ref,
    release: observer_release,
    notify: observer_notify,
};
struct State {
    connected: AtomicBool,
    overflow: AtomicBool,
}
#[repr(C)]
struct Observer {
    vtable: &'static ObserverVtable,
    refs: AtomicU32,
    sender: SyncSender<Vec<u8>>,
    state: Arc<State>,
}
struct OwnedObserver(NonNull<Observer>);
impl Drop for OwnedObserver {
    fn drop(&mut self) {
        unsafe {
            observer_release(self.0.as_ptr());
        }
    }
}

unsafe extern "system" fn observer_query(
    this: *mut Observer,
    iid: *const u8,
    output: *mut *mut c_void,
) -> i32 {
    if this.is_null() || iid.is_null() || output.is_null() {
        return 0x80004003u32 as i32;
    }
    unsafe {
        *output = std::ptr::null_mut();
    }
    if unsafe { std::slice::from_raw_parts(iid, 16) } != UNKNOWN_ID {
        return 0x80004002u32 as i32;
    }
    unsafe {
        observer_add_ref(this);
        *output = this.cast();
    }
    0
}
unsafe extern "system" fn observer_add_ref(this: *mut Observer) -> u32 {
    unsafe { (*this).refs.fetch_add(1, Ordering::Relaxed) + 1 }
}
unsafe extern "system" fn observer_release(this: *mut Observer) -> u32 {
    let previous = unsafe { (*this).refs.fetch_sub(1, Ordering::AcqRel) };
    if previous == 1 {
        drop(unsafe { Box::from_raw(this) });
        0
    } else {
        previous - 1
    }
}
unsafe extern "system" fn observer_notify(
    this: *mut Observer,
    _port: *mut c_void,
    flags: u32,
    arg: usize,
    _extra: usize,
) -> i32 {
    if this.is_null() {
        return 0x80004003u32 as i32;
    }
    // No Rust panic may unwind through the vendor worker thread.
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let observer = unsafe { &*this };
        match flags {
            1 if arg != 0 => {
                let data = unsafe { std::ptr::read_unaligned(arg as *const BorrowedData) };
                if data.size == 0 {
                    return;
                }
                if data.data.is_null() || data.size as usize > MAX_PACKET {
                    observer.state.connected.store(false, Ordering::Release);
                    return;
                }
                let bytes =
                    unsafe { std::slice::from_raw_parts(data.data, data.size as usize) }.to_vec();
                if observer.sender.try_send(bytes).is_err() {
                    observer.state.overflow.store(true, Ordering::Release);
                    observer.state.connected.store(false, Ordering::Release);
                }
            }
            2 => {
                observer.state.connected.store(false, Ordering::Release);
                let _ = observer.sender.try_send(Vec::new());
            }
            _ => {}
        }
    }));
    if result.is_err() {
        let observer = unsafe { &*this };
        observer.state.connected.store(false, Ordering::Release);
        0x80004005u32 as i32
    } else {
        0
    }
}

/// Construct and use on the same control thread. This never runs on audio/UI callbacks.
pub struct BulkTransport {
    pub name: String,
    pub identity: String,
    // The port and workers must be destroyed before the callback object/library.
    port: ComPointer,
    _device: ComPointer,
    _root: ComPointer,
    observer: OwnedObserver,
    receiver: Receiver<Vec<u8>>,
    state: Arc<State>,
    assembler: FrameAssembler,
    _library: Library,
    _apartment: Apartment,
    _lease: DeviceLease,
}

impl BulkTransport {
    pub fn open() -> Result<Self, ZgError> {
        let apartment = Apartment::new()?;
        let directory = std::env::var_os("ProgramFiles(x86)")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Program Files (x86)"));
        let path = directory.join("Yamaha/Yamaha Steinberg USB Driver/ysusb_bulklib64.dll");
        let bytes = std::fs::read(&path).map_err(|source| ZgError::Read {
            path: path.clone(),
            source,
        })?;
        if format!("{:x}", Sha256::digest(&bytes)) != DRIVER_SHA {
            return Err(error("unsupported Yamaha USB bulk library fingerprint"));
        }
        // Instantiate the class directly from the verified image, avoiding a
        // registry redirect to an unrelated COM server.
        unsafe {
            let library = Library::new(&path).map_err(|e| ZgError::Load(e.to_string()))?;
            let get_class: GetClass = *library
                .get(b"DllGetClassObject\0")
                .map_err(|e| ZgError::Load(e.to_string()))?;
            let mut raw = std::ptr::null_mut();
            check(
                "get Yamaha USB class factory",
                get_class(CLASS_ID.as_ptr(), FACTORY_ID.as_ptr(), &mut raw),
            )?;
            let factory = ComPointer(NonNull::new(raw).ok_or(ZgError::InvalidObject)?);
            let create: Create = slot(factory.0, 3)?;
            raw = std::ptr::null_mut();
            check(
                "create Yamaha USB interface",
                create(
                    factory.0.as_ptr(),
                    std::ptr::null_mut(),
                    ROOT_ID.as_ptr(),
                    &mut raw,
                ),
            )?;
            let root = ComPointer(NonNull::new(raw).ok_or(ZgError::InvalidObject)?);
            let enumerate: Enumerate = slot(root.0, 3)?;
            let mut list = DeviceList {
                count: 0,
                data: std::ptr::null_mut(),
            };
            check(
                "enumerate Yamaha USB devices",
                enumerate(root.0.as_ptr(), &mut list),
            )?;
            let allocation = TaskAllocation(list.data.cast());
            if list.count > 64 || (list.count != 0 && allocation.0.is_null()) {
                return Err(error("invalid USB device enumeration"));
            }
            let mut selected = None;
            for index in 0..list.count {
                let descriptor = std::slice::from_raw_parts(
                    list.data.add(index as usize * DEVICE_BYTES),
                    DEVICE_BYTES,
                );
                if u16_at(descriptor, 16) == YAMAHA_VENDOR_ID
                    && u16_at(descriptor, 18) == ZG01_PRODUCT_ID
                {
                    if selected.is_some() {
                        return Err(error("multiple ZG01 devices found; connect one ZG01"));
                    }
                    let name = utf16_text(&descriptor[24..24 + 512]);
                    let device_path = &descriptor[0x41c..0x61c];
                    let length = device_path
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .position(|c| *c == [0, 0])
                        .unwrap_or(256)
                        * 2;
                    if length == 0 {
                        return Err(error("ZG01 has no stable device identity"));
                    }
                    let identity = format!("{:x}", Sha256::digest(&device_path[..length]));
                    selected = Some((index, name, identity));
                }
            }
            let (index, name, identity) =
                selected.ok_or_else(|| error("ZG01 USB control device is not connected"))?;
            let lease = DeviceLease::acquire(&identity)?;
            let get_device: GetObject = slot(root.0, 4)?;
            raw = std::ptr::null_mut();
            check(
                "open ZG01 USB device",
                get_device(root.0.as_ptr(), index, &mut raw),
            )?;
            let device = ComPointer(NonNull::new(raw).ok_or(ZgError::InvalidObject)?);
            let port_count: CountPorts = slot(device.0, 3)?;
            let mut count = 0;
            check(
                "query ZG01 USB ports",
                port_count(device.0.as_ptr(), &mut count),
            )?;
            if count != 1 {
                return Err(error("unsupported ZG01 USB port layout"));
            }
            let get_port: GetObject = slot(device.0, 4)?;
            raw = std::ptr::null_mut();
            check(
                "open ZG01 USB control port",
                get_port(device.0.as_ptr(), 0, &mut raw),
            )?;
            let port = ComPointer(NonNull::new(raw).ok_or(ZgError::InvalidObject)?);
            let state = Arc::new(State {
                connected: AtomicBool::new(true),
                overflow: AtomicBool::new(false),
            });
            let (sender, receiver) = mpsc::sync_channel(8);
            let observer = OwnedObserver(Box::into_non_null(Box::new(Observer {
                vtable: &OBSERVER_VTABLE,
                refs: AtomicU32::new(1),
                sender,
                state: state.clone(),
            })));
            let subscribe: Subscribe = slot(port.0, 3)?;
            check(
                "subscribe ZG01 USB receive",
                subscribe(port.0.as_ptr(), 3, observer.0.as_ptr()),
            )?;
            // Release the temporary factory before moving the library into Self.
            drop(factory);
            Ok(Self {
                name,
                identity,
                port,
                _device: device,
                _root: root,
                observer,
                receiver,
                state,
                assembler: FrameAssembler::default(),
                _library: library,
                _apartment: apartment,
                _lease: lease,
            })
        }
    }

    pub fn send(&mut self, frame: &[u8]) -> Result<(), ZgError> {
        self.ensure_connected()?;
        if frame.is_empty() || frame.len() > MAX_PACKET {
            return Err(error("USB control packet exceeds supported size"));
        }
        let transfer: Transfer = unsafe { slot(self.port.0, 4)? };
        // Mode2 copies synchronously and always returns from DeviceIoControl's
        // direct branch; unlike modes1/3 it never retains this borrowed buffer.
        check("send ZG01 USB control packet", unsafe {
            transfer(
                self.port.0.as_ptr(),
                2,
                frame.len() as u32,
                frame.as_ptr(),
                0,
            )
        })
    }

    pub fn receive(&mut self, timeout: Duration) -> Result<Vec<Vec<u8>>, ZgError> {
        self.ensure_connected()?;
        let deadline = Instant::now() + timeout;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            match self.receiver.recv_timeout(remaining) {
                Ok(bytes) => {
                    self.ensure_connected()?;
                    let mut frames = self.assembler.push(&bytes)?;
                    while let Ok(bytes) = self.receiver.try_recv() {
                        frames.extend(self.assembler.push(&bytes)?);
                    }
                    self.ensure_connected()?;
                    if !frames.is_empty() {
                        return Ok(frames);
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => return Ok(Vec::new()),
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(error("ZG01 USB receive worker stopped"));
                }
            }
            if Instant::now() >= deadline {
                return Ok(Vec::new());
            }
        }
    }
    pub fn is_connected(&self) -> bool {
        self.state.connected.load(Ordering::Acquire)
    }
    fn ensure_connected(&self) -> Result<(), ZgError> {
        if self.state.overflow.load(Ordering::Acquire) {
            return Err(error(
                "ZG01 USB receive queue overflow; reconnect to resynchronize",
            ));
        }
        if !self.is_connected() {
            return Err(error("ZG01 USB control device disconnected"));
        }
        Ok(())
    }
}

impl Drop for BulkTransport {
    fn drop(&mut self) {
        // The vendor holds this critical section while notifying. Unsubscribe
        // waits for any active callback and releases its observer reference.
        if let Ok(unsubscribe) = unsafe { slot::<Subscribe>(self.port.0, 3) } {
            unsafe {
                unsubscribe(self.port.0.as_ptr(), 0, self.observer.0.as_ptr());
            }
        }
        self.state.connected.store(false, Ordering::Release);
    }
}

#[derive(Default)]
struct FrameAssembler {
    partial: Vec<u8>,
}
impl FrameAssembler {
    fn push(&mut self, bytes: &[u8]) -> Result<Vec<Vec<u8>>, ZgError> {
        let mut frames = Vec::new();
        for &byte in bytes {
            if byte == 0xf0 {
                self.partial.clear();
                self.partial.push(byte);
            } else if !self.partial.is_empty() {
                if self.partial.len() >= MAX_FRAME {
                    self.partial.clear();
                    return Err(error("ZG01 SysEx frame exceeded receive limit"));
                }
                self.partial.push(byte);
                if byte == 0xf7 {
                    frames.push(std::mem::take(&mut self.partial));
                }
            }
        }
        Ok(frames)
    }
}
fn utf16_text(bytes: &[u8]) -> String {
    String::from_utf16_lossy(
        &bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|v| u16::from_le_bytes(*v))
            .take_while(|&v| v != 0)
            .collect::<Vec<_>>(),
    )
}
fn u16_at(bytes: &[u8], index: usize) -> u16 {
    u16::from_le_bytes([bytes[index], bytes[index + 1]])
}
fn error(message: &str) -> ZgError {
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

struct DeviceLease(*mut std::ffi::c_void);
#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateMutexW(
        attributes: *const std::ffi::c_void,
        owner: i32,
        name: *const u16,
    ) -> *mut std::ffi::c_void;
    fn WaitForSingleObject(handle: *mut std::ffi::c_void, ms: u32) -> u32;
    fn ReleaseMutex(handle: *mut std::ffi::c_void) -> i32;
    fn CloseHandle(handle: *mut std::ffi::c_void) -> i32;
    fn GetLastError() -> u32;
}
impl DeviceLease {
    fn acquire(identity: &str) -> Result<Self, ZgError> {
        let name = format!("Local\\MixDock-ZG01-{identity}")
            .encode_utf16()
            .chain(Some(0))
            .collect::<Vec<_>>();
        let handle = unsafe { CreateMutexW(std::ptr::null(), 1, name.as_ptr()) };
        if handle.is_null() {
            return Err(ZgError::Transport("cannot acquire device edit lock".into()));
        }
        if unsafe { GetLastError() } == 183
            && !matches!(unsafe { WaitForSingleObject(handle, 0) }, 0 | 0x80)
        {
            unsafe {
                CloseHandle(handle);
            }
            return Err(ZgError::Transport(
                "another MixDock session is already editing this ZG01".into(),
            ));
        }
        Ok(Self(handle))
    }
}
impl Drop for DeviceLease {
    fn drop(&mut self) {
        unsafe {
            ReleaseMutex(self.0);
            CloseHandle(self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fragmented_batched_and_noisy_frames_remain_bounded() {
        let mut assembler = FrameAssembler::default();
        assert!(assembler.push(&[0, 1, 0xf0, 0x43]).unwrap().is_empty());
        assert_eq!(
            assembler.push(&[0x10, 0xf7, 0xf0, 0x43, 0xf7]).unwrap(),
            vec![vec![0xf0, 0x43, 0x10, 0xf7], vec![0xf0, 0x43, 0xf7]]
        );
        assert!(assembler.push(&vec![0x7f; MAX_FRAME]).unwrap().is_empty());
        assembler.push(&[0xf0]).unwrap();
        assert!(assembler.push(&vec![0; MAX_FRAME]).is_err());
    }
    #[test]
    fn callback_copies_borrowed_bytes_and_detects_queue_overflow() {
        let (sender, receiver) = mpsc::sync_channel(1);
        let state = Arc::new(State {
            connected: AtomicBool::new(true),
            overflow: AtomicBool::new(false),
        });
        let observer = OwnedObserver(
            NonNull::new(Box::into_raw(Box::new(Observer {
                vtable: &OBSERVER_VTABLE,
                refs: AtomicU32::new(1),
                sender,
                state: state.clone(),
            })))
            .unwrap(),
        );
        let mut data = [0xf0, 0x43, 0xf7];
        let descriptor = BorrowedData {
            size: 3,
            data: data.as_ptr(),
        };
        unsafe {
            observer_notify(
                observer.0.as_ptr(),
                std::ptr::null_mut(),
                1,
                &descriptor as *const _ as usize,
                0,
            );
        }
        data.fill(0);
        assert_eq!(receiver.try_recv().unwrap(), [0xf0, 0x43, 0xf7]);
        unsafe {
            observer_notify(
                observer.0.as_ptr(),
                std::ptr::null_mut(),
                1,
                &descriptor as *const _ as usize,
                0,
            );
            observer_notify(
                observer.0.as_ptr(),
                std::ptr::null_mut(),
                1,
                &descriptor as *const _ as usize,
                0,
            );
        }
        assert!(state.overflow.load(Ordering::Acquire));
        assert!(!state.connected.load(Ordering::Acquire));
    }
    #[test]
    #[ignore = "requires installed supported Yamaha driver and physical ZG01; read-only enumeration"]
    fn enumerate_physical_zg01_without_parameter_writes() {
        let transport = BulkTransport::open().unwrap();
        assert!(!transport.name.is_empty());
        assert_eq!(transport.identity.len(), 64);
        assert!(transport.is_connected());
    }
}
