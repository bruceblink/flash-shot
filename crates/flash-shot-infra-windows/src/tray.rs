//! Windows notification-area entry with capture, file, and settings commands.

use async_channel::Receiver;
use std::io;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TrayEvent {
    CaptureRequested,
    FullScreenCaptureRequested,
    FocusedWindowCaptureRequested,
    FullScreenCopyRequested,
    FullScreenSaveRequested,
    FullScreenPinRequested,
    PinClipboardImageRequested,
    DelayedCaptureRequested(u8),
    ToggleDisplayRecordingRequested,
    ToggleRecordingPauseRequested,
    ToggleAutoStartRequested,
    ToggleCaptureCursorRequested,
    ToggleCaptureShortcutRequested,
    OpenHistoryDirectoryRequested,
    OpenImageRequested,
    OpenProjectRequested,
    HistoryRequested,
    SettingsRequested,
    CheckUpdatesRequested,
    QuitRequested,
}

/// The UI language used by recording actions in the native notification-area menu.
///
/// This platform-facing enum mirrors the application's supported locales without making the
/// Windows infrastructure depend on the GPUI application crate.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TrayLocale {
    #[default]
    English,
    SimplifiedChinese,
}

#[cfg(windows)]
impl TrayLocale {
    const fn as_u8(self) -> u8 {
        match self {
            Self::English => 0,
            Self::SimplifiedChinese => 1,
        }
    }

    const fn from_u8(value: u8) -> Self {
        match value {
            1 => Self::SimplifiedChinese,
            _ => Self::English,
        }
    }
}

/// The recording lifecycle that determines the tray menu's available command.
///
/// The UI updates this value as FFmpeg changes state; the tray thread reads it only when it opens
/// a menu, keeping the displayed action aligned with the currently safe operation.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TrayRecordingState {
    #[default]
    Idle,
    Starting,
    Recording,
    Stopping,
    Paused,
    Pausing,
    Resuming,
}

/// Identifies which capture target owns the lifecycle controls currently exposed by the tray.
///
/// Idle always returns to display recording because the tray's start action begins a display
/// recording. Region and window values only describe an already-starting or active recording.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TrayRecordingTarget {
    #[default]
    Display,
    Region,
    Window,
}

/// The ownership state for the current user's Windows sign-in launch entry.
///
/// A different Flash Shot executable owns its entry, so the tray deliberately exposes it as
/// informational instead of allowing this instance to replace or remove it.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TrayAutoStartState {
    #[default]
    Disabled,
    Enabled,
    ManagedByAnotherExecutable,
}

#[cfg(windows)]
impl TrayAutoStartState {
    const fn as_u8(self) -> u8 {
        match self {
            Self::Disabled => 0,
            Self::Enabled => 1,
            Self::ManagedByAnotherExecutable => 2,
        }
    }

    const fn from_u8(value: u8) -> Self {
        match value {
            1 => Self::Enabled,
            2 => Self::ManagedByAnotherExecutable,
            _ => Self::Disabled,
        }
    }
}

#[cfg(windows)]
impl TrayRecordingState {
    /// Converts the lifecycle state to the compact value shared with the Windows tray thread.
    const fn as_u8(self) -> u8 {
        match self {
            Self::Idle => 0,
            Self::Starting => 1,
            Self::Recording => 2,
            Self::Stopping => 3,
            Self::Paused => 4,
            Self::Pausing => 5,
            Self::Resuming => 6,
        }
    }

    /// Restores a shared tray-state value, treating unknown values as the safe idle state.
    const fn from_u8(value: u8) -> Self {
        match value {
            1 => Self::Starting,
            2 => Self::Recording,
            3 => Self::Stopping,
            4 => Self::Paused,
            5 => Self::Pausing,
            6 => Self::Resuming,
            _ => Self::Idle,
        }
    }
}

#[cfg(windows)]
impl TrayRecordingTarget {
    /// Converts the target to the compact value shared with the Windows tray thread.
    const fn as_u8(self) -> u8 {
        match self {
            Self::Display => 0,
            Self::Region => 1,
            Self::Window => 2,
        }
    }

    /// Restores a shared tray target, falling back to the safe display start action.
    const fn from_u8(value: u8) -> Self {
        match value {
            1 => Self::Region,
            2 => Self::Window,
            _ => Self::Display,
        }
    }

    const fn label(self, locale: TrayLocale) -> &'static str {
        match (locale, self) {
            (TrayLocale::English, Self::Display) => "display",
            (TrayLocale::English, Self::Region) => "selected area",
            (TrayLocale::English, Self::Window) => "window",
            (TrayLocale::SimplifiedChinese, Self::Display) => "屏幕",
            (TrayLocale::SimplifiedChinese, Self::Region) => "选定区域",
            (TrayLocale::SimplifiedChinese, Self::Window) => "窗口",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TrayNotification {
    pub title: String,
    pub body: String,
}

impl TrayNotification {
    pub fn new(title: impl Into<String>, body: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            body: body.into(),
        }
    }
}

pub struct TrayService {
    listener: platform::TrayListener,
}

impl TrayService {
    pub fn start() -> io::Result<(Self, Receiver<TrayEvent>)> {
        let (listener, events) = platform::TrayListener::start()?;
        Ok((Self { listener }, events))
    }

    pub fn is_active(&self) -> bool {
        self.listener.is_active()
    }

    pub fn notify(&self, notification: TrayNotification) -> io::Result<()> {
        self.listener.notify(notification)
    }

    /// Updates the recording command shown the next time the user opens the tray menu.
    pub fn set_recording_state(&self, state: TrayRecordingState) {
        self.listener.set_recording_state(state);
    }

    /// Updates the target named by pause, resume, and stop actions in the next tray menu.
    pub fn set_recording_target(&self, target: TrayRecordingTarget) {
        self.listener.set_recording_target(target);
    }

    /// Updates the language used for recording actions in the next tray menu.
    pub fn set_locale(&self, locale: TrayLocale) {
        self.listener.set_locale(locale);
    }

    /// Updates the ownership-aware sign-in command shown the next time the tray menu opens.
    pub fn set_auto_start_state(&self, state: TrayAutoStartState) {
        self.listener.set_auto_start_state(state);
    }

    /// Updates the cursor check mark shown the next time the user opens the tray menu.
    pub fn set_capture_cursor_enabled(&self, enabled: bool) {
        self.listener.set_capture_cursor_enabled(enabled);
    }

    /// Updates the hotkey check mark shown the next time the user opens the tray menu.
    pub fn set_capture_shortcut_enabled(&self, enabled: bool) {
        self.listener.set_capture_shortcut_enabled(enabled);
    }
}

#[cfg(windows)]
mod platform {
    use super::{
        TrayAutoStartState, TrayEvent, TrayLocale, TrayNotification, TrayRecordingState,
        TrayRecordingTarget,
    };
    use async_channel::Receiver;
    use std::{
        io,
        mem::size_of,
        ptr,
        sync::{
            Arc, Mutex,
            atomic::{AtomicBool, AtomicU8, Ordering},
            mpsc::{self, SyncSender},
        },
        thread::{self, JoinHandle},
    };
    use windows_sys::Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
        System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId},
        UI::{
            Shell::{
                NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIM_ADD, NIM_DELETE,
                NIM_MODIFY, NOTIFYICONDATAW, Shell_NotifyIconW,
            },
            WindowsAndMessaging::{
                AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu,
                DestroyWindow, DispatchMessageW, GWLP_USERDATA, GetCursorPos, GetMessageW,
                GetWindowLongPtrW, HMENU, IDI_APPLICATION, LoadIconW, MF_CHECKED, MF_GRAYED,
                MF_POPUP, MF_SEPARATOR, MF_STRING, MSG, PostMessageW, PostThreadMessageW,
                RegisterClassW, SetForegroundWindow, SetWindowLongPtrW, TPM_RETURNCMD,
                TPM_RIGHTBUTTON, TrackPopupMenu, TranslateMessage, WM_APP, WM_CONTEXTMENU,
                WM_LBUTTONUP, WM_NULL, WM_QUIT, WM_RBUTTONUP, WNDCLASSW,
            },
        },
    };

    const ICON_ID: u32 = 1;
    const TRAY_CALLBACK: u32 = WM_APP + 1;
    const TRAY_COMMAND: u32 = WM_APP + 2;
    const MENU_CAPTURE: usize = 1;
    const MENU_FULL_SCREEN_CAPTURE: usize = 2;
    const MENU_FULL_SCREEN_COPY: usize = 3;
    const MENU_DELAYED_CAPTURE_3_SECONDS: usize = 4;
    const MENU_DELAYED_CAPTURE_5_SECONDS: usize = 5;
    const MENU_DELAYED_CAPTURE_10_SECONDS: usize = 6;
    const MENU_TOGGLE_DISPLAY_RECORDING: usize = 7;
    const MENU_TOGGLE_RECORDING_PAUSE: usize = 8;
    const MENU_TOGGLE_AUTO_START: usize = 9;
    const MENU_TOGGLE_CAPTURE_CURSOR: usize = 10;
    const MENU_OPEN_HISTORY_DIRECTORY: usize = 11;
    const MENU_OPEN_IMAGE: usize = 12;
    const MENU_HISTORY: usize = 13;
    const MENU_SETTINGS: usize = 14;
    const MENU_QUIT: usize = 15;
    const MENU_OPEN_PROJECT: usize = 16;
    const MENU_CHECK_UPDATES: usize = 17;
    const MENU_FULL_SCREEN_SAVE: usize = 18;
    const MENU_PIN_CLIPBOARD_IMAGE: usize = 19;
    const MENU_TOGGLE_CAPTURE_SHORTCUT: usize = 20;
    const MENU_FULL_SCREEN_PIN: usize = 21;
    const WINDOW_CLASS: &str = "FlashShot.TrayWindow";

    /// Keeps the native root popup ordered around the single high-frequency Capture action.
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub(super) enum TrayRootMenuEntry {
        Capture,
        MoreCaptureOptions,
        Separator,
        Recording,
        Files,
        System,
        Quit,
    }

    /// Lists root-level tray entries so Capture cannot accidentally move behind a submenu.
    pub(super) const fn tray_root_menu_layout() -> &'static [TrayRootMenuEntry] {
        &[
            TrayRootMenuEntry::Capture,
            TrayRootMenuEntry::MoreCaptureOptions,
            TrayRootMenuEntry::Separator,
            TrayRootMenuEntry::Recording,
            TrayRootMenuEntry::Files,
            TrayRootMenuEntry::Separator,
            TrayRootMenuEntry::System,
            TrayRootMenuEntry::Separator,
            TrayRootMenuEntry::Quit,
        ]
    }

    pub struct TrayListener {
        thread_id: u32,
        thread: Option<JoinHandle<()>>,
        commands: Arc<Mutex<Vec<TrayCommand>>>,
        menu_state: TrayMenuState,
        active: Arc<AtomicBool>,
    }

    enum TrayCommand {
        Notify(TrayNotification),
    }

    #[derive(Clone)]
    struct TrayMenuState {
        recording_state: Arc<AtomicU8>,
        recording_target: Arc<AtomicU8>,
        locale: Arc<AtomicU8>,
        auto_start_state: Arc<AtomicU8>,
        capture_cursor_enabled: Arc<AtomicBool>,
        capture_shortcut_enabled: Arc<AtomicBool>,
    }

    struct TrayWindowContext {
        events: async_channel::Sender<TrayEvent>,
        menu_state: TrayMenuState,
    }

    impl TrayListener {
        pub fn start() -> io::Result<(Self, Receiver<TrayEvent>)> {
            let (event_tx, event_rx) = async_channel::bounded(4);
            let (ready_tx, ready_rx) = mpsc::sync_channel(1);
            let commands = Arc::new(Mutex::new(Vec::new()));
            let thread_commands = commands.clone();
            let menu_state = TrayMenuState {
                recording_state: Arc::new(AtomicU8::new(TrayRecordingState::Idle.as_u8())),
                recording_target: Arc::new(AtomicU8::new(TrayRecordingTarget::Display.as_u8())),
                locale: Arc::new(AtomicU8::new(TrayLocale::English.as_u8())),
                auto_start_state: Arc::new(AtomicU8::new(TrayAutoStartState::Disabled.as_u8())),
                capture_cursor_enabled: Arc::new(AtomicBool::new(false)),
                capture_shortcut_enabled: Arc::new(AtomicBool::new(true)),
            };
            let thread_menu_state = menu_state.clone();
            let active = Arc::new(AtomicBool::new(false));
            let thread_active = active.clone();
            let thread = thread::Builder::new()
                .name("flash-shot-tray".to_owned())
                .spawn(move || {
                    message_loop(
                        event_tx,
                        ready_tx,
                        thread_commands,
                        thread_menu_state,
                        thread_active,
                    )
                })?;
            match ready_rx.recv() {
                Ok(Ok(thread_id)) => Ok((
                    Self {
                        thread_id,
                        thread: Some(thread),
                        commands,
                        menu_state,
                        active,
                    },
                    event_rx,
                )),
                Ok(Err(error)) => {
                    let _ = thread.join();
                    Err(error)
                }
                Err(_) => {
                    let _ = thread.join();
                    Err(io::Error::other("tray listener stopped during startup"))
                }
            }
        }

        pub fn is_active(&self) -> bool {
            self.thread.is_some() && self.active.load(Ordering::Acquire)
        }

        pub fn notify(&self, notification: TrayNotification) -> io::Result<()> {
            if !self.is_active() {
                return Err(io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "tray listener is not active",
                ));
            }
            let mut commands = self
                .commands
                .lock()
                .map_err(|_| io::Error::other("tray command queue poisoned"))?;
            commands.push(TrayCommand::Notify(notification));
            drop(commands);
            // SAFETY: thread_id belongs to the active listener and the command only reads its queue.
            if unsafe { PostThreadMessageW(self.thread_id, TRAY_COMMAND, 0, 0) } == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        }

        /// Shares the application recording state with the tray thread without blocking UI work.
        pub fn set_recording_state(&self, state: TrayRecordingState) {
            self.menu_state
                .recording_state
                .store(state.as_u8(), Ordering::Release);
        }

        /// Shares the active capture target with the tray thread without blocking UI work.
        pub fn set_recording_target(&self, target: TrayRecordingTarget) {
            self.menu_state
                .recording_target
                .store(target.as_u8(), Ordering::Release);
        }

        /// Shares the active UI locale with the tray thread without blocking application work.
        pub fn set_locale(&self, locale: TrayLocale) {
            self.menu_state
                .locale
                .store(locale.as_u8(), Ordering::Release);
        }

        /// Shares the latest sign-in entry ownership with the tray thread without blocking UI work.
        pub fn set_auto_start_state(&self, state: TrayAutoStartState) {
            self.menu_state
                .auto_start_state
                .store(state.as_u8(), Ordering::Release);
        }

        /// Shares the persisted cursor preference with the tray thread without blocking UI work.
        pub fn set_capture_cursor_enabled(&self, enabled: bool) {
            self.menu_state
                .capture_cursor_enabled
                .store(enabled, Ordering::Release);
        }

        /// Shares the live hotkey state with the tray thread without blocking UI work.
        pub fn set_capture_shortcut_enabled(&self, enabled: bool) {
            self.menu_state
                .capture_shortcut_enabled
                .store(enabled, Ordering::Release);
        }
    }

    impl Drop for TrayListener {
        fn drop(&mut self) {
            if let Some(thread) = self.thread.take() {
                // SAFETY: thread_id identifies the listener thread and WM_QUIT ends its loop.
                unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, 0 as WPARAM, 0 as LPARAM) };
                if thread.join().is_err() {
                    log::warn!(target: "flash_shot::tray", "tray_thread_join_failed");
                }
            }
        }
    }

    fn message_loop(
        events: async_channel::Sender<TrayEvent>,
        ready: SyncSender<io::Result<u32>>,
        commands: Arc<Mutex<Vec<TrayCommand>>>,
        menu_state: TrayMenuState,
        active: Arc<AtomicBool>,
    ) {
        let context = Box::new(TrayWindowContext { events, menu_state });
        let result = unsafe { create_tray(&context) };
        let (window, mut icon) = match result {
            Ok(value) => value,
            Err(error) => {
                let _ = ready.send(Err(error));
                return;
            }
        };
        // SAFETY: called on the listener thread.
        let thread_id = unsafe { GetCurrentThreadId() };
        active.store(true, Ordering::Release);
        if ready.send(Ok(thread_id)).is_err() {
            active.store(false, Ordering::Release);
            unsafe { remove_tray(window, &icon) };
            return;
        }

        let mut message = MSG::default();
        loop {
            // SAFETY: message is a valid output buffer and the filter is unrestricted.
            let result = unsafe { GetMessageW(&mut message, ptr::null_mut(), 0, 0) };
            if result <= 0 {
                break;
            }
            if message.message == TRAY_COMMAND {
                process_commands(&commands, &mut icon);
            } else {
                unsafe {
                    TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
        }
        active.store(false, Ordering::Release);
        unsafe { remove_tray(window, &icon) };
    }

    unsafe fn create_tray(context: &TrayWindowContext) -> io::Result<(HWND, NOTIFYICONDATAW)> {
        let class = wide(WINDOW_CLASS);
        let instance = unsafe { GetModuleHandleW(ptr::null()) };
        if instance.is_null() {
            return Err(io::Error::last_os_error());
        }
        let window_class = WNDCLASSW {
            lpfnWndProc: Some(tray_window_proc),
            hInstance: instance,
            lpszClassName: class.as_ptr(),
            ..Default::default()
        };
        if unsafe { RegisterClassW(&window_class) } == 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(1410) {
                return Err(error);
            }
        }
        let window = unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                class.as_ptr(),
                0,
                0,
                0,
                0,
                0,
                // A message-only window cannot be made foreground. The tray popup must have a
                // regular hidden top-level owner for Windows to display it reliably.
                ptr::null_mut(),
                ptr::null_mut(),
                instance,
                ptr::null(),
            )
        };
        if window.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: the boxed context lives for the lifetime of the listener thread and is
        // cleared only after the message window is destroyed.
        unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, context as *const _ as isize) };

        let app_icon = unsafe { LoadIconW(instance, ptr::without_provenance(1)) };
        let icon_handle = if app_icon.is_null() {
            unsafe { LoadIconW(ptr::null_mut(), IDI_APPLICATION) }
        } else {
            app_icon
        };
        let mut icon = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: window,
            uID: ICON_ID,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: TRAY_CALLBACK,
            hIcon: icon_handle,
            ..Default::default()
        };
        copy_wide(&mut icon.szTip, "Flash Shot");
        if unsafe { Shell_NotifyIconW(NIM_ADD, &icon) } == 0 {
            unsafe { DestroyWindow(window) };
            return Err(io::Error::last_os_error());
        }
        Ok((window, icon))
    }

    fn process_commands(commands: &Mutex<Vec<TrayCommand>>, icon: &mut NOTIFYICONDATAW) {
        let commands = match commands.lock() {
            Ok(mut commands) => std::mem::take(&mut *commands),
            Err(_) => {
                log::warn!(target: "flash_shot::tray", "tray_command_queue_poisoned");
                return;
            }
        };
        for command in commands {
            match command {
                TrayCommand::Notify(notification) => show_notification(icon, notification),
            }
        }
    }

    fn show_notification(icon: &mut NOTIFYICONDATAW, notification: TrayNotification) {
        icon.uFlags = NIF_INFO;
        icon.dwInfoFlags = NIIF_INFO;
        copy_wide(&mut icon.szInfoTitle, &notification.title);
        copy_wide(&mut icon.szInfo, &notification.body);
        // SAFETY: icon is registered by this listener thread and contains valid, NUL-terminated text.
        if unsafe { Shell_NotifyIconW(NIM_MODIFY, icon) } == 0 {
            log::warn!(target: "flash_shot::tray", "tray_notification_failed error={}", io::Error::last_os_error());
        }
        icon.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    }

    unsafe extern "system" fn tray_window_proc(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if message == TRAY_CALLBACK {
            // SAFETY: create_tray installs this pointer before registering the icon, and the
            // listener keeps the boxed context alive until after DestroyWindow returns.
            let context =
                unsafe { GetWindowLongPtrW(window, GWLP_USERDATA) } as *const TrayWindowContext;
            if let Some(context) = unsafe { context.as_ref() } {
                handle_tray_message(window, lparam as u32, context);
            }
            return 0;
        }
        // SAFETY: unhandled messages use the standard message-window behavior.
        unsafe { DefWindowProcW(window, message, wparam, lparam) }
    }

    /// Opens the native popup for a shell click and forwards its selected command to GPUI.
    fn handle_tray_message(window: HWND, message: u32, context: &TrayWindowContext) {
        if tray_menu_requested(message)
            && let Some(event) = show_menu(
                window,
                TrayRecordingState::from_u8(
                    context.menu_state.recording_state.load(Ordering::Acquire),
                ),
                TrayRecordingTarget::from_u8(
                    context.menu_state.recording_target.load(Ordering::Acquire),
                ),
                TrayLocale::from_u8(context.menu_state.locale.load(Ordering::Acquire)),
                TrayAutoStartState::from_u8(
                    context.menu_state.auto_start_state.load(Ordering::Acquire),
                ),
                context
                    .menu_state
                    .capture_cursor_enabled
                    .load(Ordering::Acquire),
                context
                    .menu_state
                    .capture_shortcut_enabled
                    .load(Ordering::Acquire),
            )
        {
            let _ = context.events.try_send(event);
        }
    }

    pub(super) fn tray_menu_requested(message: u32) -> bool {
        // Windows 11 can report a context-menu callback while earlier shell versions report
        // button-up events, so accept both forms.
        matches!(message, WM_LBUTTONUP | WM_RBUTTONUP | WM_CONTEXTMENU)
    }

    /// Builds a popup menu that labels and enables the recording command for its current state.
    fn show_menu(
        window: HWND,
        recording_state: TrayRecordingState,
        recording_target: TrayRecordingTarget,
        locale: TrayLocale,
        auto_start_state: TrayAutoStartState,
        capture_cursor_enabled: bool,
        capture_shortcut_enabled: bool,
    ) -> Option<TrayEvent> {
        let menu = build_menu(
            recording_state,
            recording_target,
            locale,
            auto_start_state,
            capture_cursor_enabled,
            capture_shortcut_enabled,
        )?;
        // The popup must own foreground before Windows reports the selected root command.
        unsafe { SetForegroundWindow(window) };
        let mut cursor = POINT::default();
        let command = if unsafe { GetCursorPos(&mut cursor) } != 0 {
            unsafe {
                TrackPopupMenu(
                    menu,
                    TPM_RETURNCMD | TPM_RIGHTBUTTON,
                    cursor.x,
                    cursor.y,
                    0,
                    window,
                    ptr::null(),
                )
            }
        } else {
            0
        };
        // Windows otherwise keeps the popup associated with this foreground window and can
        // suppress the next taskbar interaction after a dismissal.
        unsafe { PostMessageW(window, WM_NULL, 0, 0) };
        unsafe { DestroyMenu(menu) };
        tray_event_for_command(command as usize)
    }

    /// Builds the native popup separately so its root order can be verified without a shell click.
    pub(super) fn build_menu(
        recording_state: TrayRecordingState,
        recording_target: TrayRecordingTarget,
        locale: TrayLocale,
        auto_start_state: TrayAutoStartState,
        capture_cursor_enabled: bool,
        capture_shortcut_enabled: bool,
    ) -> Option<HMENU> {
        // SAFETY: menu is owned here and destroyed before return.
        let menu = unsafe { CreatePopupMenu() };
        if menu.is_null() {
            return None;
        }
        // The root owns its submenus, so destroying it below releases the entire menu tree.
        let more_capture_menu = unsafe { CreatePopupMenu() };
        let recording_menu = unsafe { CreatePopupMenu() };
        let files_menu = unsafe { CreatePopupMenu() };
        let system_menu = unsafe { CreatePopupMenu() };
        if more_capture_menu.is_null()
            || recording_menu.is_null()
            || files_menu.is_null()
            || system_menu.is_null()
        {
            unsafe { DestroyMenu(menu) };
            return None;
        }
        let more_capture_options = wide("More capture options");
        let recording_group = wide("Recording");
        let files_group = wide("Files");
        let system_group = wide("System");
        let capture = wide("Capture");
        let full_screen_capture = wide("Capture full screen");
        let full_screen_copy = wide("Copy full screen to clipboard");
        let full_screen_save = wide("Save full screen");
        let full_screen_pin = wide("Pin full screen");
        let delayed_capture_3_seconds = wide("Capture in 3 seconds");
        let delayed_capture_5_seconds = wide("Capture in 5 seconds");
        let delayed_capture_10_seconds = wide("Capture in 10 seconds");
        let (recording_label, recording_enabled) =
            recording_menu_presentation(recording_state, recording_target, locale);
        let toggle_display_recording = wide(&recording_label);
        let toggle_recording_pause =
            recording_pause_menu_presentation(recording_state, recording_target, locale)
                .map(|label| wide(&label));
        let (auto_start_label, auto_start_enabled) = auto_start_menu_presentation(auto_start_state);
        let toggle_auto_start = wide(auto_start_label);
        let capture_cursor = wide("Include cursor in captures");
        let capture_shortcut = wide("Enable global capture shortcut");
        let pin_clipboard_image = wide("Pin clipboard image");
        let open_history_directory = wide("Open screenshot folder");
        let open_image = wide("Open image");
        let open_project = wide("Open editable project");
        let history = wide("Screenshot history");
        let settings = wide("Settings");
        let check_updates = wide("Check for updates");
        let quit = wide("Quit Flash Shot");
        unsafe {
            AppendMenuW(
                more_capture_menu,
                MF_STRING,
                MENU_FULL_SCREEN_CAPTURE,
                full_screen_capture.as_ptr(),
            );
            AppendMenuW(
                more_capture_menu,
                MF_STRING,
                MENU_FULL_SCREEN_COPY,
                full_screen_copy.as_ptr(),
            );
            AppendMenuW(
                more_capture_menu,
                MF_STRING,
                MENU_FULL_SCREEN_SAVE,
                full_screen_save.as_ptr(),
            );
            AppendMenuW(
                more_capture_menu,
                MF_STRING,
                MENU_FULL_SCREEN_PIN,
                full_screen_pin.as_ptr(),
            );
            AppendMenuW(
                more_capture_menu,
                MF_STRING,
                MENU_DELAYED_CAPTURE_3_SECONDS,
                delayed_capture_3_seconds.as_ptr(),
            );
            AppendMenuW(
                more_capture_menu,
                MF_STRING,
                MENU_DELAYED_CAPTURE_5_SECONDS,
                delayed_capture_5_seconds.as_ptr(),
            );
            AppendMenuW(
                more_capture_menu,
                MF_STRING,
                MENU_DELAYED_CAPTURE_10_SECONDS,
                delayed_capture_10_seconds.as_ptr(),
            );
            AppendMenuW(
                recording_menu,
                if recording_enabled {
                    MF_STRING
                } else {
                    MF_STRING | MF_GRAYED
                },
                MENU_TOGGLE_DISPLAY_RECORDING,
                toggle_display_recording.as_ptr(),
            );
            if let Some(toggle_recording_pause) = toggle_recording_pause.as_ref() {
                AppendMenuW(
                    recording_menu,
                    MF_STRING,
                    MENU_TOGGLE_RECORDING_PAUSE,
                    toggle_recording_pause.as_ptr(),
                );
            }
            AppendMenuW(
                files_menu,
                MF_STRING,
                MENU_PIN_CLIPBOARD_IMAGE,
                pin_clipboard_image.as_ptr(),
            );
            AppendMenuW(
                files_menu,
                MF_STRING,
                MENU_OPEN_HISTORY_DIRECTORY,
                open_history_directory.as_ptr(),
            );
            AppendMenuW(files_menu, MF_STRING, MENU_OPEN_IMAGE, open_image.as_ptr());
            AppendMenuW(
                files_menu,
                MF_STRING,
                MENU_OPEN_PROJECT,
                open_project.as_ptr(),
            );
            AppendMenuW(files_menu, MF_STRING, MENU_HISTORY, history.as_ptr());
            AppendMenuW(
                system_menu,
                MF_STRING
                    | if capture_shortcut_enabled {
                        MF_CHECKED
                    } else {
                        0
                    },
                MENU_TOGGLE_CAPTURE_SHORTCUT,
                capture_shortcut.as_ptr(),
            );
            AppendMenuW(
                system_menu,
                MF_STRING
                    | if capture_cursor_enabled {
                        MF_CHECKED
                    } else {
                        0
                    },
                MENU_TOGGLE_CAPTURE_CURSOR,
                capture_cursor.as_ptr(),
            );
            AppendMenuW(
                system_menu,
                if auto_start_enabled {
                    MF_STRING
                } else {
                    MF_STRING | MF_GRAYED
                },
                MENU_TOGGLE_AUTO_START,
                toggle_auto_start.as_ptr(),
            );
            AppendMenuW(system_menu, MF_STRING, MENU_SETTINGS, settings.as_ptr());
            AppendMenuW(
                system_menu,
                MF_STRING,
                MENU_CHECK_UPDATES,
                check_updates.as_ptr(),
            );
            for entry in tray_root_menu_layout() {
                match entry {
                    TrayRootMenuEntry::Capture => {
                        AppendMenuW(menu, MF_STRING, MENU_CAPTURE, capture.as_ptr());
                    }
                    TrayRootMenuEntry::MoreCaptureOptions => {
                        AppendMenuW(
                            menu,
                            MF_POPUP,
                            more_capture_menu as usize,
                            more_capture_options.as_ptr(),
                        );
                    }
                    TrayRootMenuEntry::Separator => {
                        AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());
                    }
                    TrayRootMenuEntry::Recording => {
                        AppendMenuW(
                            menu,
                            MF_POPUP,
                            recording_menu as usize,
                            recording_group.as_ptr(),
                        );
                    }
                    TrayRootMenuEntry::Files => {
                        AppendMenuW(menu, MF_POPUP, files_menu as usize, files_group.as_ptr());
                    }
                    TrayRootMenuEntry::System => {
                        AppendMenuW(menu, MF_POPUP, system_menu as usize, system_group.as_ptr());
                    }
                    TrayRootMenuEntry::Quit => {
                        AppendMenuW(menu, MF_STRING, MENU_QUIT, quit.as_ptr());
                    }
                }
            }
        }
        Some(menu)
    }

    pub(super) fn tray_event_for_command(command: usize) -> Option<TrayEvent> {
        match command {
            MENU_CAPTURE => Some(TrayEvent::CaptureRequested),
            MENU_FULL_SCREEN_CAPTURE => Some(TrayEvent::FullScreenCaptureRequested),
            MENU_FULL_SCREEN_COPY => Some(TrayEvent::FullScreenCopyRequested),
            MENU_FULL_SCREEN_SAVE => Some(TrayEvent::FullScreenSaveRequested),
            MENU_FULL_SCREEN_PIN => Some(TrayEvent::FullScreenPinRequested),
            MENU_PIN_CLIPBOARD_IMAGE => Some(TrayEvent::PinClipboardImageRequested),
            MENU_DELAYED_CAPTURE_3_SECONDS => Some(TrayEvent::DelayedCaptureRequested(3)),
            MENU_DELAYED_CAPTURE_5_SECONDS => Some(TrayEvent::DelayedCaptureRequested(5)),
            MENU_DELAYED_CAPTURE_10_SECONDS => Some(TrayEvent::DelayedCaptureRequested(10)),
            MENU_TOGGLE_DISPLAY_RECORDING => Some(TrayEvent::ToggleDisplayRecordingRequested),
            MENU_TOGGLE_RECORDING_PAUSE => Some(TrayEvent::ToggleRecordingPauseRequested),
            MENU_TOGGLE_AUTO_START => Some(TrayEvent::ToggleAutoStartRequested),
            MENU_TOGGLE_CAPTURE_CURSOR => Some(TrayEvent::ToggleCaptureCursorRequested),
            MENU_TOGGLE_CAPTURE_SHORTCUT => Some(TrayEvent::ToggleCaptureShortcutRequested),
            MENU_OPEN_HISTORY_DIRECTORY => Some(TrayEvent::OpenHistoryDirectoryRequested),
            MENU_OPEN_IMAGE => Some(TrayEvent::OpenImageRequested),
            MENU_OPEN_PROJECT => Some(TrayEvent::OpenProjectRequested),
            MENU_HISTORY => Some(TrayEvent::HistoryRequested),
            MENU_SETTINGS => Some(TrayEvent::SettingsRequested),
            MENU_CHECK_UPDATES => Some(TrayEvent::CheckUpdatesRequested),
            MENU_QUIT => Some(TrayEvent::QuitRequested),
            _ => None,
        }
    }

    /// Returns the recording menu text and whether it can be invoked for each lifecycle state.
    pub(super) fn recording_menu_presentation(
        state: TrayRecordingState,
        target: TrayRecordingTarget,
        locale: TrayLocale,
    ) -> (String, bool) {
        let target = target.label(locale);
        match (locale, state) {
            (TrayLocale::English, TrayRecordingState::Idle) => {
                ("Start display recording".to_owned(), true)
            }
            (TrayLocale::English, TrayRecordingState::Starting) => {
                (format!("Starting {target} recording..."), false)
            }
            (TrayLocale::English, TrayRecordingState::Recording) => {
                (format!("Stop {target} recording"), true)
            }
            (TrayLocale::English, TrayRecordingState::Stopping) => {
                (format!("Stopping {target} recording..."), false)
            }
            (TrayLocale::English, TrayRecordingState::Paused) => {
                (format!("Stop {target} recording"), true)
            }
            (TrayLocale::English, TrayRecordingState::Pausing) => {
                (format!("Pausing {target} recording..."), false)
            }
            (TrayLocale::English, TrayRecordingState::Resuming) => {
                (format!("Resuming {target} recording..."), false)
            }
            (TrayLocale::SimplifiedChinese, TrayRecordingState::Idle) => {
                ("开始录制屏幕".to_owned(), true)
            }
            (TrayLocale::SimplifiedChinese, TrayRecordingState::Starting) => {
                (format!("正在开始录制{target}..."), false)
            }
            (TrayLocale::SimplifiedChinese, TrayRecordingState::Recording) => {
                (format!("停止录制{target}"), true)
            }
            (TrayLocale::SimplifiedChinese, TrayRecordingState::Stopping) => {
                (format!("正在停止录制{target}..."), false)
            }
            (TrayLocale::SimplifiedChinese, TrayRecordingState::Paused) => {
                (format!("停止录制{target}"), true)
            }
            (TrayLocale::SimplifiedChinese, TrayRecordingState::Pausing) => {
                (format!("正在暂停录制{target}..."), false)
            }
            (TrayLocale::SimplifiedChinese, TrayRecordingState::Resuming) => {
                (format!("正在恢复录制{target}..."), false)
            }
        }
    }

    /// Exposes pause controls only while FFmpeg has an active recording process to control.
    pub(super) fn recording_pause_menu_presentation(
        state: TrayRecordingState,
        target: TrayRecordingTarget,
        locale: TrayLocale,
    ) -> Option<String> {
        let target = target.label(locale);
        match (locale, state) {
            (TrayLocale::English, TrayRecordingState::Recording) => {
                Some(format!("Pause {target} recording"))
            }
            (TrayLocale::English, TrayRecordingState::Paused) => {
                Some(format!("Resume {target} recording"))
            }
            (TrayLocale::SimplifiedChinese, TrayRecordingState::Recording) => {
                Some(format!("暂停录制{target}"))
            }
            (TrayLocale::SimplifiedChinese, TrayRecordingState::Paused) => {
                Some(format!("恢复录制{target}"))
            }
            (
                _,
                TrayRecordingState::Idle
                | TrayRecordingState::Starting
                | TrayRecordingState::Stopping
                | TrayRecordingState::Pausing
                | TrayRecordingState::Resuming,
            ) => None,
        }
    }

    /// Returns a safe sign-in command label, preserving an entry owned by another executable.
    pub(super) fn auto_start_menu_presentation(state: TrayAutoStartState) -> (&'static str, bool) {
        match state {
            TrayAutoStartState::Disabled => ("Start with Windows", true),
            TrayAutoStartState::Enabled => ("Stop starting with Windows", true),
            TrayAutoStartState::ManagedByAnotherExecutable => {
                ("Start with Windows managed by another install", false)
            }
        }
    }

    unsafe fn remove_tray(window: HWND, icon: &NOTIFYICONDATAW) {
        unsafe {
            Shell_NotifyIconW(NIM_DELETE, icon);
            DestroyWindow(window);
        }
    }

    fn wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(Some(0)).collect()
    }

    fn copy_wide(target: &mut [u16], value: &str) {
        target.fill(0);
        let encoded: Vec<u16> = value.encode_utf16().collect();
        let length = encoded.len().min(target.len().saturating_sub(1));
        target[..length].copy_from_slice(&encoded[..length]);
        target[length] = 0;
    }
}

#[cfg(not(windows))]
mod platform {
    use super::{
        TrayAutoStartState, TrayEvent, TrayLocale, TrayNotification, TrayRecordingState,
        TrayRecordingTarget,
    };
    use async_channel::Receiver;
    use std::io;

    pub struct TrayListener;

    impl TrayListener {
        pub fn start() -> io::Result<(Self, Receiver<TrayEvent>)> {
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "tray integration is currently Windows-only",
            ))
        }

        pub fn is_active(&self) -> bool {
            false
        }

        pub fn notify(&self, _notification: TrayNotification) -> io::Result<()> {
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "tray notifications are currently Windows-only",
            ))
        }

        pub fn set_recording_state(&self, _state: TrayRecordingState) {}

        pub fn set_recording_target(&self, _target: TrayRecordingTarget) {}

        pub fn set_locale(&self, _locale: TrayLocale) {}

        pub fn set_auto_start_state(&self, _state: TrayAutoStartState) {}

        pub fn set_capture_cursor_enabled(&self, _enabled: bool) {}

        pub fn set_capture_shortcut_enabled(&self, _enabled: bool) {}
    }
}

#[cfg(test)]
mod tests {
    #[cfg(windows)]
    use super::{TrayNotification, TrayService};

    #[cfg(windows)]
    #[test]
    #[ignore = "requires explicit native desktop permission"]
    fn tray_starts_and_stops_cleanly() {
        crate::native_desktop_tests::require_permission();
        let (tray, _events) = TrayService::start().unwrap();
        assert!(tray.is_active());
        tray.notify(TrayNotification::new("Flash Shot", "Notification test"))
            .unwrap();
        drop(tray);
    }

    #[cfg(windows)]
    #[test]
    fn tray_clicks_request_the_popup_menu() {
        use super::platform::tray_menu_requested;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            WM_CONTEXTMENU, WM_LBUTTONUP, WM_RBUTTONUP,
        };

        assert!(tray_menu_requested(WM_LBUTTONUP));
        assert!(tray_menu_requested(WM_RBUTTONUP));
        assert!(tray_menu_requested(WM_CONTEXTMENU));
        assert!(!tray_menu_requested(0));
    }

    #[cfg(windows)]
    #[test]
    fn tray_root_keeps_capture_as_the_first_direct_action() {
        use super::platform::{TrayRootMenuEntry, tray_root_menu_layout};

        assert_eq!(
            tray_root_menu_layout(),
            &[
                TrayRootMenuEntry::Capture,
                TrayRootMenuEntry::MoreCaptureOptions,
                TrayRootMenuEntry::Separator,
                TrayRootMenuEntry::Recording,
                TrayRootMenuEntry::Files,
                TrayRootMenuEntry::Separator,
                TrayRootMenuEntry::System,
                TrayRootMenuEntry::Separator,
                TrayRootMenuEntry::Quit,
            ]
        );
    }

    #[cfg(windows)]
    #[test]
    fn native_tray_menu_places_capture_before_all_submenus() {
        use super::platform::build_menu;
        use super::{TrayAutoStartState, TrayLocale, TrayRecordingState, TrayRecordingTarget};
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            DestroyMenu, GetMenuItemCount, GetMenuItemID, GetSubMenu,
        };

        let menu = build_menu(
            TrayRecordingState::Idle,
            TrayRecordingTarget::Display,
            TrayLocale::English,
            TrayAutoStartState::Disabled,
            false,
            true,
        )
        .expect("native tray popup should allocate");
        // The direct Capture command uses the stable command id 1 and must precede the More
        // submenu so a taskbar click reaches it without a second hover or click.
        assert_eq!(unsafe { GetMenuItemID(menu, 0) }, 1);
        assert!(!unsafe { GetSubMenu(menu, 1) }.is_null());
        assert_eq!(unsafe { GetMenuItemCount(menu) }, 9);
        unsafe { DestroyMenu(menu) };
    }

    #[cfg(windows)]
    #[test]
    fn native_tray_menu_uses_the_selected_locale_for_recording_actions() {
        use super::platform::build_menu;
        use super::{TrayAutoStartState, TrayLocale, TrayRecordingState, TrayRecordingTarget};
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            DestroyMenu, GetMenuStringW, GetSubMenu, MF_BYCOMMAND,
        };

        let menu = build_menu(
            TrayRecordingState::Recording,
            TrayRecordingTarget::Region,
            TrayLocale::SimplifiedChinese,
            TrayAutoStartState::Disabled,
            false,
            true,
        )
        .expect("native tray popup should allocate");
        let recording_menu = unsafe { GetSubMenu(menu, 3) };
        assert!(!recording_menu.is_null());
        let mut buffer = [0u16; 128];
        let length = unsafe {
            GetMenuStringW(
                recording_menu,
                7,
                buffer.as_mut_ptr(),
                buffer.len() as i32,
                MF_BYCOMMAND,
            )
        };
        assert_eq!(
            String::from_utf16_lossy(&buffer[..length as usize]),
            "停止录制选定区域"
        );
        unsafe { DestroyMenu(menu) };
    }

    #[cfg(windows)]
    #[test]
    fn delayed_capture_menu_items_dispatch_their_configured_delays() {
        use super::{TrayEvent, platform::tray_event_for_command};

        assert_eq!(
            tray_event_for_command(4),
            Some(TrayEvent::DelayedCaptureRequested(3))
        );
        assert_eq!(
            tray_event_for_command(5),
            Some(TrayEvent::DelayedCaptureRequested(5))
        );
        assert_eq!(
            tray_event_for_command(6),
            Some(TrayEvent::DelayedCaptureRequested(10))
        );
    }

    #[cfg(windows)]
    #[test]
    fn full_screen_menu_item_dispatches_the_full_screen_event() {
        use super::{TrayEvent, platform::tray_event_for_command};

        assert_eq!(
            tray_event_for_command(2),
            Some(TrayEvent::FullScreenCaptureRequested)
        );
    }

    #[cfg(windows)]
    #[test]
    fn full_screen_copy_menu_item_dispatches_the_clipboard_event() {
        use super::{TrayEvent, platform::tray_event_for_command};

        assert_eq!(
            tray_event_for_command(3),
            Some(TrayEvent::FullScreenCopyRequested)
        );
    }

    #[cfg(windows)]
    #[test]
    fn full_screen_save_menu_item_dispatches_the_managed_save_event() {
        use super::{TrayEvent, platform::tray_event_for_command};

        assert_eq!(
            tray_event_for_command(18),
            Some(TrayEvent::FullScreenSaveRequested)
        );
    }

    #[cfg(windows)]
    #[test]
    fn full_screen_pin_menu_item_dispatches_the_pinned_capture_event() {
        use super::{TrayEvent, platform::tray_event_for_command};

        assert_eq!(
            tray_event_for_command(21),
            Some(TrayEvent::FullScreenPinRequested)
        );
    }

    #[cfg(windows)]
    #[test]
    fn clipboard_pin_menu_item_dispatches_the_pin_event() {
        use super::{TrayEvent, platform::tray_event_for_command};

        assert_eq!(
            tray_event_for_command(19),
            Some(TrayEvent::PinClipboardImageRequested)
        );
    }

    #[cfg(windows)]
    #[test]
    fn screenshot_folder_menu_item_dispatches_the_directory_event() {
        use super::{TrayEvent, platform::tray_event_for_command};

        assert_eq!(
            tray_event_for_command(11),
            Some(TrayEvent::OpenHistoryDirectoryRequested)
        );
    }

    #[cfg(windows)]
    #[test]
    fn cursor_menu_item_dispatches_the_persisted_capture_preference_toggle() {
        use super::{TrayEvent, platform::tray_event_for_command};

        assert_eq!(
            tray_event_for_command(10),
            Some(TrayEvent::ToggleCaptureCursorRequested)
        );
    }

    #[cfg(windows)]
    #[test]
    fn shortcut_menu_item_dispatches_the_persisted_hotkey_toggle() {
        use super::{TrayEvent, platform::tray_event_for_command};

        assert_eq!(
            tray_event_for_command(20),
            Some(TrayEvent::ToggleCaptureShortcutRequested)
        );
    }

    #[cfg(windows)]
    #[test]
    fn project_menu_item_dispatches_the_editable_project_loader() {
        use super::{TrayEvent, platform::tray_event_for_command};

        assert_eq!(
            tray_event_for_command(16),
            Some(TrayEvent::OpenProjectRequested)
        );
    }

    #[cfg(windows)]
    #[test]
    fn update_menu_item_dispatches_only_an_explicit_update_check() {
        use super::{TrayEvent, platform::tray_event_for_command};

        assert_eq!(
            tray_event_for_command(17),
            Some(TrayEvent::CheckUpdatesRequested)
        );
    }

    #[cfg(windows)]
    #[test]
    fn auto_start_menu_item_dispatches_the_ownership_aware_toggle_event() {
        use super::{TrayEvent, platform::tray_event_for_command};

        assert_eq!(
            tray_event_for_command(9),
            Some(TrayEvent::ToggleAutoStartRequested)
        );
    }

    #[cfg(windows)]
    #[test]
    fn recording_menu_item_dispatches_the_recording_toggle_event() {
        use super::{TrayEvent, platform::tray_event_for_command};

        assert_eq!(
            tray_event_for_command(7),
            Some(TrayEvent::ToggleDisplayRecordingRequested)
        );
    }

    #[cfg(windows)]
    #[test]
    fn pause_menu_item_dispatches_the_pause_toggle_event() {
        use super::{TrayEvent, platform::tray_event_for_command};

        assert_eq!(
            tray_event_for_command(8),
            Some(TrayEvent::ToggleRecordingPauseRequested)
        );
    }

    #[cfg(windows)]
    #[test]
    fn recording_menu_labels_prevent_conflicting_lifecycle_operations() {
        use super::{
            TrayAutoStartState, TrayLocale, TrayRecordingState, TrayRecordingTarget,
            platform::{
                auto_start_menu_presentation, recording_menu_presentation,
                recording_pause_menu_presentation,
            },
        };

        for (target, target_label) in [
            (TrayRecordingTarget::Display, "display"),
            (TrayRecordingTarget::Region, "selected area"),
            (TrayRecordingTarget::Window, "window"),
        ] {
            let states = [
                (
                    TrayRecordingState::Idle,
                    "Start display recording".to_owned(),
                    true,
                    None,
                ),
                (
                    TrayRecordingState::Starting,
                    format!("Starting {target_label} recording..."),
                    false,
                    None,
                ),
                (
                    TrayRecordingState::Recording,
                    format!("Stop {target_label} recording"),
                    true,
                    Some(format!("Pause {target_label} recording")),
                ),
                (
                    TrayRecordingState::Stopping,
                    format!("Stopping {target_label} recording..."),
                    false,
                    None,
                ),
                (
                    TrayRecordingState::Paused,
                    format!("Stop {target_label} recording"),
                    true,
                    Some(format!("Resume {target_label} recording")),
                ),
                (
                    TrayRecordingState::Pausing,
                    format!("Pausing {target_label} recording..."),
                    false,
                    None,
                ),
                (
                    TrayRecordingState::Resuming,
                    format!("Resuming {target_label} recording..."),
                    false,
                    None,
                ),
            ];

            for (state, expected_label, expected_enabled, expected_pause) in states {
                assert_eq!(
                    recording_menu_presentation(state, target, TrayLocale::English),
                    (expected_label, expected_enabled)
                );
                assert_eq!(
                    recording_pause_menu_presentation(state, target, TrayLocale::English),
                    expected_pause
                );
            }
        }
        assert_eq!(
            auto_start_menu_presentation(TrayAutoStartState::Disabled),
            ("Start with Windows", true)
        );
        assert_eq!(
            auto_start_menu_presentation(TrayAutoStartState::Enabled),
            ("Stop starting with Windows", true)
        );
        assert_eq!(
            auto_start_menu_presentation(TrayAutoStartState::ManagedByAnotherExecutable),
            ("Start with Windows managed by another install", false)
        );
    }

    #[cfg(windows)]
    #[test]
    fn recording_menu_labels_follow_the_selected_locale() {
        use super::platform::{recording_menu_presentation, recording_pause_menu_presentation};
        use super::{TrayLocale, TrayRecordingState, TrayRecordingTarget};

        assert_eq!(
            recording_menu_presentation(
                TrayRecordingState::Idle,
                TrayRecordingTarget::Display,
                TrayLocale::SimplifiedChinese,
            ),
            ("开始录制屏幕".to_owned(), true)
        );
        assert_eq!(
            recording_menu_presentation(
                TrayRecordingState::Starting,
                TrayRecordingTarget::Window,
                TrayLocale::SimplifiedChinese,
            ),
            ("正在开始录制窗口...".to_owned(), false)
        );
        assert_eq!(
            recording_menu_presentation(
                TrayRecordingState::Recording,
                TrayRecordingTarget::Region,
                TrayLocale::SimplifiedChinese,
            ),
            ("停止录制选定区域".to_owned(), true)
        );
        assert_eq!(
            recording_pause_menu_presentation(
                TrayRecordingState::Recording,
                TrayRecordingTarget::Display,
                TrayLocale::SimplifiedChinese,
            ),
            Some("暂停录制屏幕".to_owned())
        );
        assert_eq!(
            recording_pause_menu_presentation(
                TrayRecordingState::Paused,
                TrayRecordingTarget::Window,
                TrayLocale::SimplifiedChinese,
            ),
            Some("恢复录制窗口".to_owned())
        );
    }
}
