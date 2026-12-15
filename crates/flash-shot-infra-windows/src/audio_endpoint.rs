//! Read-only Windows Core Audio render endpoint inventory.
//!
//! This does not activate an audio client, start a stream, or imply that a
//! listed endpoint supports loopback capture. Call from a background worker.

use std::io;

#[cfg(any(windows, test))]
const MAX_RENDER_ENDPOINTS: usize = 1024;

/// A consistent snapshot of active playback endpoints and the multimedia default.
/// Windows endpoint identifiers are opaque, exact strings, not friendly names.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RenderEndpointInventory {
    active_ids: Vec<String>,
    default_multimedia_id: Option<String>,
}

impl RenderEndpointInventory {
    /// Stable lexical order, independent of the platform enumeration order.
    pub fn active_ids(&self) -> &[String] {
        &self.active_ids
    }

    /// The default for the eMultimedia role, if the OS reported one.
    pub fn default_multimedia_id(&self) -> Option<&str> {
        self.default_multimedia_id.as_deref()
    }
}

/// Queries only active render endpoint metadata. Inconsistent snapshots are
/// rejected; a caller can retry after an endpoint change. No endpoint is opened
/// for capture and this function is not a real-time or cancellable operation.
pub fn discover_render_endpoints() -> io::Result<RenderEndpointInventory> {
    #[cfg(windows)]
    {
        native::discover()
    }
    #[cfg(not(windows))]
    {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Windows Core Audio render endpoints require Windows",
        ))
    }
}

#[cfg(any(windows, test))]
fn validate_inventory(
    mut active_ids: Vec<String>,
    default_multimedia_id: Option<String>,
) -> io::Result<RenderEndpointInventory> {
    if active_ids.len() > MAX_RENDER_ENDPOINTS {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Core Audio endpoint count exceeds the bounded inventory limit",
        ));
    }
    if active_ids.iter().any(|id| id.trim().is_empty()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Core Audio returned an empty endpoint identity",
        ));
    }
    active_ids.sort_unstable();
    if active_ids.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Core Audio returned duplicate active endpoint identities",
        ));
    }
    if let Some(default_id) = &default_multimedia_id
        && active_ids.binary_search(default_id).is_err()
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Core Audio default endpoint is absent from the active inventory; retry discovery",
        ));
    }
    Ok(RenderEndpointInventory {
        active_ids,
        default_multimedia_id,
    })
}

#[cfg(windows)]
mod native {
    use super::{MAX_RENDER_ENDPOINTS, RenderEndpointInventory, validate_inventory};
    use std::io;
    use windows::{
        Win32::{
            Media::Audio::{
                DEVICE_STATE_ACTIVE, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator,
                eMultimedia, eRender,
            },
            System::Com::{
                CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
                CoUninitialize,
            },
        },
        core::{HRESULT, PWSTR},
    };

    // HRESULT_FROM_WIN32(ERROR_NOT_FOUND): the endpoint role has no default.
    const NO_DEFAULT_ENDPOINT: HRESULT = HRESULT(0x80070490_u32 as i32);

    struct Apartment;

    impl Apartment {
        fn initialize() -> io::Result<Self> {
            // SAFETY: this thread owns the matching COM initialization. S_FALSE
            // is successful and still requires one CoUninitialize.
            unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }
                .ok()
                .map_err(|error| api_error("CoInitializeEx", error))?;
            Ok(Self)
        }
    }

    impl Drop for Apartment {
        fn drop(&mut self) {
            // SAFETY: one successful initialization on this same thread.
            unsafe { CoUninitialize() };
        }
    }

    struct EndpointId(PWSTR);

    impl Drop for EndpointId {
        fn drop(&mut self) {
            // SAFETY: IMMDevice::GetId allocates this string with the COM
            // task allocator, and this guard takes sole ownership.
            unsafe { CoTaskMemFree(Some(self.0.0.cast())) };
        }
    }

    fn api_error(operation: &str, error: windows::core::Error) -> io::Error {
        io::Error::other(format!(
            "Core Audio {operation} failed (HRESULT 0x{:08x}): {error}",
            error.code().0 as u32
        ))
    }

    fn endpoint_id(device: &IMMDevice) -> io::Result<String> {
        // SAFETY: the COM interface is live on this initialized thread.
        let state = unsafe { device.GetState() }
            .map_err(|error| api_error("IMMDevice::GetState", error))?;
        if state != DEVICE_STATE_ACTIVE {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Core Audio endpoint state changed during discovery; retry discovery",
            ));
        }
        // SAFETY: GetId returns a task-allocated, NUL-terminated UTF-16 string.
        let id = EndpointId(
            unsafe { device.GetId() }.map_err(|error| api_error("IMMDevice::GetId", error))?,
        );
        if id.0.is_null() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Core Audio returned a null endpoint identity",
            ));
        }
        // SAFETY: the string is owned by the guard and remains valid here.
        unsafe { id.0.to_string() }.map_err(|error| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("invalid Core Audio UTF-16 identity: {error}"),
            )
        })
    }

    pub(super) fn discover() -> io::Result<RenderEndpointInventory> {
        // Keep the apartment guard alive longer than all COM interfaces.
        let _apartment = Apartment::initialize()?;
        // SAFETY: COM is initialized, and this class exposes IMMDeviceEnumerator.
        let enumerator: IMMDeviceEnumerator =
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
                .map_err(|error| api_error("CoCreateInstance(MMDeviceEnumerator)", error))?;
        // SAFETY: only render endpoints with active device state are enumerated;
        // no IAudioClient interface is activated.
        let collection = unsafe { enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) }
            .map_err(|error| api_error("EnumAudioEndpoints", error))?;
        let count = unsafe { collection.GetCount() }
            .map_err(|error| api_error("IMMDeviceCollection::GetCount", error))?;
        if count as usize > MAX_RENDER_ENDPOINTS {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Core Audio endpoint count exceeds the bounded inventory limit",
            ));
        }
        let mut active_ids = Vec::new();
        active_ids
            .try_reserve_exact(count as usize)
            .map_err(io::Error::other)?;
        for index in 0..count {
            // SAFETY: index is below the collection's reported count.
            let device = unsafe { collection.Item(index) }
                .map_err(|error| api_error("IMMDeviceCollection::Item", error))?;
            active_ids.push(endpoint_id(&device)?);
        }
        // SAFETY: this is metadata lookup, not stream activation. A missing
        // default is different from an unexpected COM/service failure.
        let default_multimedia_id =
            match unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia) } {
                Ok(device) => Some(endpoint_id(&device)?),
                Err(error) if error.code() == NO_DEFAULT_ENDPOINT => None,
                Err(error) => return Err(api_error("GetDefaultAudioEndpoint", error)),
            };
        validate_inventory(active_ids, default_multimedia_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s2b_native_render_inventory_has_stable_exact_identity_and_optional_default() {
        let inventory = validate_inventory(
            vec!["opaque-B".to_owned(), "Opaque-A".to_owned()],
            Some("opaque-B".to_owned()),
        )
        .unwrap();
        assert_eq!(inventory.active_ids(), ["Opaque-A", "opaque-B"]);
        assert_eq!(inventory.default_multimedia_id(), Some("opaque-B"));
        let empty = validate_inventory(vec![], None).unwrap();
        assert!(empty.active_ids().is_empty());
        assert_eq!(empty.default_multimedia_id(), None);
        let no_default = validate_inventory(vec!["active".to_owned()], None).unwrap();
        assert_eq!(no_default.active_ids(), ["active"]);
        assert_eq!(no_default.default_multimedia_id(), None);
    }

    #[test]
    fn s2b_native_render_inventory_rejects_inconsistent_or_excessive_snapshots() {
        for (ids, default_id) in [
            (vec!["id".to_owned(), "id".to_owned()], None),
            (vec![" ".to_owned()], None),
            (vec!["id".to_owned()], Some("ID".to_owned())),
            (vec![], Some("missing".to_owned())),
            (
                (0..=MAX_RENDER_ENDPOINTS)
                    .map(|index| format!("id-{index}"))
                    .collect(),
                None,
            ),
        ] {
            assert_eq!(
                validate_inventory(ids, default_id).unwrap_err().kind(),
                io::ErrorKind::InvalidData
            );
        }
    }

    #[cfg(not(windows))]
    #[test]
    fn s2b_native_render_inventory_is_unsupported_outside_windows() {
        assert_eq!(
            discover_render_endpoints().unwrap_err().kind(),
            io::ErrorKind::Unsupported
        );
    }
}
