use crate::audio::Queue;
use anyhow::{Context, Result, ensure};
use std::{
    collections::HashMap,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    path::Path,
    ptr::{null, null_mut},
    sync::{Arc, mpsc},
    thread,
    time::Duration,
};
use windows::{
    Win32::{
        Foundation::{HANDLE, RPC_E_CHANGED_MODE},
        Media::Audio::*,
        System::{
            Com::{StructuredStorage::PROPVARIANT, *},
            Variant::VT_BLOB,
        },
    },
    core::{HRESULT, Interface, Ref, implement},
};
use windows_sys::{
    Wdk::System::SystemServices::RtlGetVersion,
    Win32::{
        Foundation::{INVALID_HANDLE_VALUE, WAIT_FAILED},
        Graphics::Gdi::*,
        System::{Diagnostics::ToolHelp::*, SystemInformation::OSVERSIONINFOW, Threading::*},
        UI::{Shell::*, WindowsAndMessaging::*},
    },
};

#[derive(Clone, Debug)]
pub struct App {
    pub key: String,
    pub name: String,
    pub pids: Vec<u32>,
    pub icon: Option<Arc<image::RgbaImage>>,
    pub active: bool,
}

pub fn supported() -> bool {
    let mut version = OSVERSIONINFOW {
        dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    unsafe { RtlGetVersion(&mut version) == 0 && version.dwBuildNumber >= 20348 }
}

struct Apartment(bool);

impl Apartment {
    fn enter() -> Result<Self> {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        // Discovery can run on a UI thread already initialized as STA.
        if hr == RPC_E_CHANGED_MODE {
            return Ok(Self(false));
        }
        hr.ok()?;
        Ok(Self(true))
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

fn parents(fallback: &mut HashMap<u32, Option<String>>) -> Result<HashMap<u32, u32>> {
    unsafe {
        let raw = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if raw == INVALID_HANDLE_VALUE {
            return Err(std::io::Error::last_os_error().into());
        }
        let snapshot = OwnedHandle::from_raw_handle(raw);
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut result = HashMap::new();
        let mut found = Process32FirstW(snapshot.as_raw_handle(), &mut entry);
        while found != 0 {
            result.insert(entry.th32ProcessID, entry.th32ParentProcessID);
            // A protected game can expose an audio session while refusing a
            // process handle. The process snapshot still supplies its name.
            if let Some(path) = fallback.get_mut(&entry.th32ProcessID) {
                let len = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                if len > 0 {
                    *path = Some(String::from_utf16_lossy(&entry.szExeFile[..len]));
                }
            }
            found = Process32NextW(snapshot.as_raw_handle(), &mut entry);
        }
        Ok(result)
    }
}

fn executable(pid: u32) -> Option<String> {
    unsafe {
        let raw = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if raw.is_null() {
            return None;
        }
        let process = OwnedHandle::from_raw_handle(raw);
        let mut path = [0; 1024];
        let mut len = path.len() as u32;
        (QueryFullProcessImageNameW(process.as_raw_handle(), 0, path.as_mut_ptr(), &mut len) != 0)
            .then(|| String::from_utf16_lossy(&path[..len as usize]))
    }
}

fn app_icon(path: &str) -> Option<Arc<image::RgbaImage>> {
    const SIDE: i32 = 32;
    let path: Vec<_> = path.encode_utf16().chain([0]).collect();
    unsafe {
        let mut file = SHFILEINFOW::default();
        if SHGetFileInfoW(
            path.as_ptr(),
            0,
            &mut file,
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON,
        ) == 0
        {
            return None;
        }
        let dc = CreateCompatibleDC(null_mut());
        let mut info = BITMAPINFO::default();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = SIDE;
        info.bmiHeader.biHeight = -SIDE;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        let mut bits = null_mut();
        let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        let mut result = None;
        if !dc.is_null() && !bitmap.is_null() {
            let old = SelectObject(dc, bitmap);
            let pixels =
                std::slice::from_raw_parts_mut(bits.cast::<u8>(), (SIDE * SIDE * 4) as usize);
            pixels.fill(0);
            if DrawIconEx(dc, 0, 0, file.hIcon, SIDE, SIDE, 0, null_mut(), DI_NORMAL) != 0 {
                GdiFlush();
                for pixel in pixels.as_chunks_mut::<4>().0 {
                    pixel.swap(0, 2);
                }
                result = image::RgbaImage::from_raw(SIDE as u32, SIDE as u32, pixels.to_vec())
                    .map(Arc::new);
            }
            SelectObject(dc, old);
        }
        DeleteObject(bitmap);
        DeleteDC(dc);
        DestroyIcon(file.hIcon);
        result
    }
}

fn render_sessions() -> Result<HashMap<u32, bool>> {
    let mut result = HashMap::new();
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let devices = enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        for i in 0..devices.GetCount()? {
            // A device or session can disappear during enumeration.
            let Ok(sessions) = devices
                .Item(i)
                .and_then(|d| d.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None))
                .and_then(|m| m.GetSessionEnumerator())
            else {
                continue;
            };
            for j in 0..sessions.GetCount()? {
                let Ok(control) = sessions
                    .GetSession(j)
                    .and_then(|s| s.cast::<IAudioSessionControl2>())
                else {
                    continue;
                };
                let (Ok(pid), Ok(state)) = (control.GetProcessId(), control.GetState()) else {
                    continue;
                };
                if pid != 0 && pid != std::process::id() && state != AudioSessionStateExpired {
                    *result.entry(pid).or_default() |= state == AudioSessionStateActive;
                }
            }
        }
    }
    Ok(result)
}

// WASAPI includes all descendants, even helpers with a different executable.
// Attribute nested sessions to the outermost captured tree to avoid doubling audio.
fn outer_root(pid: u32, parents: &HashMap<u32, u32>, roots: &HashMap<u32, String>) -> u32 {
    let mut root = pid;
    let mut cursor = pid;
    for _ in 0..parents.len() {
        let Some(&parent) = parents.get(&cursor) else {
            break;
        };
        if parent == 0 || parent == pid {
            break;
        }
        if roots.contains_key(&parent) {
            root = parent;
        }
        cursor = parent;
    }
    root
}

#[test]
fn nested_sessions_share_a_capture_but_siblings_do_not() {
    let parents = HashMap::from([(10, 1), (20, 10), (30, 20), (40, 1)]);
    let roots = HashMap::from([
        (10, "player.exe".into()),
        (30, "helper.exe".into()),
        (40, "player.exe".into()),
    ]);
    assert_eq!(outer_root(30, &parents, &roots), 10);
    assert_eq!(outer_root(10, &parents, &roots), 10);
    assert_eq!(outer_root(40, &parents, &roots), 40);
}

pub fn sessions(icons: bool) -> Result<Vec<App>> {
    let _com = Apartment::enter()?;
    let sessions = render_sessions()?;
    let mut paths: HashMap<_, _> = sessions.keys().map(|&pid| (pid, executable(pid))).collect();
    let mut fallback: HashMap<_, _> = paths
        .iter()
        .filter(|(_, path)| path.is_none())
        .map(|(&pid, _)| (pid, None))
        .collect();
    let parents = parents(&mut fallback)?;
    let mut roots = HashMap::new();
    let mut states = HashMap::<u32, bool>::new();
    for (pid, active) in sessions {
        let Some(path) = paths[&pid]
            .clone()
            .or_else(|| fallback.remove(&pid).flatten())
        else {
            continue;
        };
        let key = path.to_lowercase();
        let mut root = pid;
        // Browsers often render from a short-lived audio utility process.
        // Only promote through the same executable, never a launcher or shell.
        for _ in 0..parents.len() {
            let Some(&parent) = parents.get(&root) else {
                break;
            };
            if parent == 0
                || parent == pid
                || paths
                    .entry(parent)
                    .or_insert_with(|| executable(parent))
                    .as_ref()
                    .is_none_or(|p| p.to_lowercase() != key)
            {
                break;
            }
            root = parent;
        }
        roots.insert(root, path);
        *states.entry(root).or_default() |= active;
    }
    let mut apps = HashMap::new();
    for (pid, active) in states {
        let root = outer_root(pid, &parents, &roots);
        let path = &roots[&root];
        let key = path.to_lowercase();
        let app = apps.entry(key.clone()).or_insert_with(|| App {
            key,
            name: Path::new(path)
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            pids: Vec::new(),
            icon: if icons { app_icon(path) } else { None },
            active: false,
        });
        app.active |= active;
        app.pids.push(root);
    }
    let mut apps: Vec<_> = apps.into_values().collect();
    for app in &mut apps {
        app.pids.sort_unstable();
        app.pids.dedup();
    }
    apps.sort_by_cached_key(|a| (!a.active, a.name.to_lowercase(), a.key.clone()));
    Ok(apps)
}

#[implement(IActivateAudioInterfaceCompletionHandler)]
struct Completion(mpsc::Sender<()>);

impl IActivateAudioInterfaceCompletionHandler_Impl for Completion_Impl {
    fn ActivateCompleted(
        &self,
        _: Ref<'_, IActivateAudioInterfaceAsyncOperation>,
    ) -> windows::core::Result<()> {
        let _ = self.0.send(());
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub enum Target {
    System,
    App(u32),
}

fn activate(target: Target) -> Result<IAudioClient> {
    let (pid, mode) = match target {
        Target::System => (
            std::process::id(),
            PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE,
        ),
        Target::App(pid) => (pid, PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE),
    };
    let mut params = AUDIOCLIENT_ACTIVATION_PARAMS {
        ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
        Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
            ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                TargetProcessId: pid,
                ProcessLoopbackMode: mode,
            },
        },
    };
    let (done, wait) = mpsc::channel();
    let handler: IActivateAudioInterfaceCompletionHandler = Completion(done).into();
    unsafe {
        // The BLOB borrows stack memory. PROPVARIANT::drop would CoTaskMemFree it.
        let mut variant = std::mem::ManuallyDrop::new(PROPVARIANT::default());
        let value = &mut *variant.Anonymous.Anonymous;
        value.vt = VT_BLOB;
        value.Anonymous.blob = BLOB {
            cbSize: size_of_val(&params) as u32,
            pBlobData: (&raw mut params).cast(),
        };
        let operation = ActivateAudioInterfaceAsync(
            VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
            &IAudioClient::IID,
            Some(&*variant),
            &handler,
        )?;
        wait.recv_timeout(Duration::from_secs(5))
            .context("Process audio activation timed out")?;
        let mut status = HRESULT::default();
        let mut interface = None;
        operation.GetActivateResult(&mut status, &mut interface)?;
        status.ok()?;
        Ok(interface.context("Missing process audio client")?.cast()?)
    }
}

pub struct Capture {
    stop: mpsc::Sender<()>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Capture {
    pub fn ended(&self) -> bool {
        self.worker
            .as_ref()
            .is_none_or(thread::JoinHandle::is_finished)
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

pub fn capture(target: Target, queue: Queue) -> Result<Capture> {
    ensure!(
        supported(),
        "Process audio requires Windows build 20348 or newer"
    );
    let pid = match target {
        Target::System => std::process::id(),
        Target::App(pid) => {
            ensure!(
                pid != 0 && pid != std::process::id(),
                "Invalid audio process"
            );
            pid
        }
    };
    let (stop, stopping) = mpsc::channel();
    let (ready, started) = mpsc::channel();
    let worker = thread::Builder::new()
        .name(format!("audio-{pid}"))
        .spawn(move || {
            if let Err(error) = record(target, queue, stopping, &ready)
                && let Err(mpsc::SendError(Err(error))) = ready.send(Err(error))
            {
                eprintln!("Process audio {pid}: {error:#}");
            }
        })?;
    let capture = Capture {
        stop,
        worker: Some(worker),
    };
    started.recv()??;
    Ok(capture)
}

fn record(
    target: Target,
    queue: Queue,
    stopping: mpsc::Receiver<()>,
    ready: &mpsc::Sender<Result<()>>,
) -> Result<()> {
    let _com = Apartment::enter()?;
    unsafe {
        let raw = CreateEventW(null(), 0, 0, null());
        if raw.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }
        let event = OwnedHandle::from_raw_handle(raw);
        let client = activate(target)?;
        // The virtual process device does not implement GetMixFormat.
        let format = WAVEFORMATEX {
            wFormatTag: 3, // WAVE_FORMAT_IEEE_FLOAT
            nChannels: 2,
            nSamplesPerSec: 48_000,
            nAvgBytesPerSec: 48_000 * 8,
            nBlockAlign: 8,
            wBitsPerSample: 32,
            cbSize: 0,
        };
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_LOOPBACK
                | AUDCLNT_STREAMFLAGS_EVENTCALLBACK
                | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
            0,
            0,
            &format,
            None,
        )?;
        client.SetEventHandle(HANDLE(event.as_raw_handle()))?;
        let reader: IAudioCaptureClient = client.GetService()?;
        client.Start()?;
        let _ = ready.send(Ok(()));
        let result = drain(&reader, &queue, &event, stopping);
        client.Stop()?;
        result
    }
}

fn drain(
    reader: &IAudioCaptureClient,
    queue: &Queue,
    event: &OwnedHandle,
    stopping: mpsc::Receiver<()>,
) -> Result<()> {
    unsafe {
        while matches!(stopping.try_recv(), Err(mpsc::TryRecvError::Empty)) {
            if WaitForSingleObject(event.as_raw_handle(), 30) == WAIT_FAILED {
                return Err(std::io::Error::last_os_error().into());
            }
            while reader.GetNextPacketSize()? > 0 {
                let (mut data, mut count, mut flags) = (null_mut(), 0, 0);
                reader.GetBuffer(&mut data, &mut count, &mut flags, None, None)?;
                if let Ok(mut frames) = queue.lock() {
                    let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null();
                    for i in 0..count as usize {
                        if frames.len() >= crate::audio::CAPACITY {
                            frames.pop_front();
                        }
                        frames.push_back(if silent {
                            [0.0; 2]
                        } else {
                            data.cast::<[f32; 2]>().add(i).read_unaligned()
                        });
                    }
                }
                reader.ReleaseBuffer(count)?;
            }
        }
    }
    Ok(())
}
