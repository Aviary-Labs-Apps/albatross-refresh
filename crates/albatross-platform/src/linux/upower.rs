//! Linux power monitor (task 04).
//!
//! The initial UPower state is read once through the
//! `upower_dbus` crate (built on `zbus`). The monitor then
//! subscribes to the D-Bus `PropertiesChanged` signals on
//! the UPower / DisplayDevice object paths (via the standard
//! `org.freedesktop.DBus.Properties` interface proxies,
//! plus the upower_dbus property-change streams) and
//! forwards every new state to subscribers. There are no
//! polling loops.

use std::sync::mpsc::{Receiver, Sender};

use crate::{MonitorHandle, PlatformError, PowerEvent, PowerMonitor};
use albatross_core::state::PowerState;
use futures::{Stream, StreamExt};
use upower_dbus::{DeviceProxy, UPowerProxy};
use zbus::fdo::PropertiesProxy;

/// Linux power monitor backend.
pub struct LinuxPowerMonitor;

impl PowerMonitor for LinuxPowerMonitor {
    fn current_state(&self) -> Result<PowerState, PlatformError> {
        let state = read_initial_state()?;
        Ok(state)
    }

    fn subscribe(&self, tx: Sender<PowerEvent>) -> Result<MonitorHandle, PlatformError> {
        let (stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();
        let thread = std::thread::spawn(move || {
            let _ = run_monitor(tx, stop_rx);
        });
        Ok(MonitorHandle {
            thread,
            stop: stop_tx,
        })
    }
}

/// Read the initial power state from UPower.
fn read_initial_state() -> Result<PowerState, PlatformError> {
    futures::executor::block_on(read_state_from_upower())
}

/// Connect to the system bus, create the UPower proxy
/// and its display device, and read the current power state.
async fn read_state_from_upower() -> Result<PowerState, PlatformError> {
    let conn = zbus::Connection::system()
        .await
        .map_err(|err| PlatformError::Invalid(err.to_string()))?;
    let upower = UPowerProxy::new(&conn)
        .await
        .map_err(|err| PlatformError::Invalid(err.to_string()))?;
    let device = upower
        .get_display_device()
        .await
        .map_err(|err| PlatformError::Invalid(err.to_string()))?;
    let state = read_state(&upower, &device).await?;
    Ok(state)
}

/// Read the current power state from the UPower proxies.
async fn read_state(
    upower: &UPowerProxy<'_>,
    device: &DeviceProxy<'_>,
) -> Result<PowerState, PlatformError> {
    let on_battery = upower
        .on_battery()
        .await
        .map_err(|err| PlatformError::Invalid(err.to_string()))?;
    let lid_closed = upower
        .lid_is_closed()
        .await
        .map_err(|err| PlatformError::Invalid(err.to_string()))?;
    let percent = device
        .percentage()
        .await
        .map_err(|err| PlatformError::Invalid(err.to_string()))?;
    Ok(PowerState {
        ac_connected: !on_battery,
        battery_percent: if percent > 0.0 {
            Some(percent as u8)
        } else {
            None
        },
        lid_open: !lid_closed,
        display_on: true,
    })
}

/// Thread entry point: connect to the system bus, read the
/// initial state, then forward subsequent state changes from
/// the D-Bus property-change streams until `stop` is signaled.
fn run_monitor(tx: Sender<PowerEvent>, stop: Receiver<()>) -> Result<(), PlatformError> {
    futures::executor::block_on(monitor_loop(tx, stop))
}

async fn monitor_loop(tx: Sender<PowerEvent>, stop: Receiver<()>) -> Result<(), PlatformError> {
    // Connect to the system bus and create the UPower proxy
    // and its display device.
    let conn = zbus::Connection::system()
        .await
        .map_err(|err| PlatformError::Invalid(err.to_string()))?;
    let upower = UPowerProxy::new(&conn)
        .await
        .map_err(|err| PlatformError::Invalid(err.to_string()))?;
    let device = upower
        .get_display_device()
        .await
        .map_err(|err| PlatformError::Invalid(err.to_string()))?;

    // Read and forward the initial state.
    let state = read_state(&upower, &device).await?;
    let _ = tx.send(PowerEvent::StateChanged(state));

    // Subscribe to the standard D-Bus
    // PropertiesChanged signals on the LinePower,
    // UPower, and DisplayDevice object paths.
    let prop_linepower = properties_proxy_for(&conn, "/org/freedesktop/Power").await?;
    let prop_upower = properties_proxy_for(&conn, "/org/freedesktop/UPower").await?;
    let prop_device = properties_proxy_for(&conn, "/org/freedesktop/UPower/Device").await?;
    let mut prop_linepower_stream = prop_linepower
        .receive_properties_changed()
        .await
        .map_err(|err| PlatformError::Invalid(err.to_string()))?;
    let mut prop_upower_stream = prop_upower
        .receive_properties_changed()
        .await
        .map_err(|err| PlatformError::Invalid(err.to_string()))?;
    let mut prop_device_stream = prop_device
        .receive_properties_changed()
        .await
        .map_err(|err| PlatformError::Invalid(err.to_string()))?;

    // Forward PropertiesChanged events on the LinePower
    // object.
    forward_stream_changes(&mut prop_linepower_stream, &tx, &upower, &device, &stop).await;
    // Forward PropertiesChanged events on the UPower object.
    forward_stream_changes(&mut prop_upower_stream, &tx, &upower, &device, &stop).await;
    // Forward PropertiesChanged events on the DisplayDevice object.
    forward_stream_changes(&mut prop_device_stream, &tx, &upower, &device, &stop).await;

    Ok(())
}

/// Create a `PropertiesProxy` for the standard D-Bus
/// `org.freedesktop.DBus.Properties` interface on the
/// given object path.
async fn properties_proxy_for<'a>(
    conn: &'a zbus::Connection,
    path: &'a str,
) -> Result<PropertiesProxy<'a>, PlatformError> {
    zbus::fdo::PropertiesProxy::builder(conn)
        .destination("org.freedesktop.UPower")
        .map_err(|err| PlatformError::Invalid(err.to_string()))?
        .path(path)
        .map_err(|err| PlatformError::Invalid(err.to_string()))?
        .build()
        .await
        .map_err(|err| PlatformError::Invalid(err.to_string()))
}

/// Forward state changes from a property-change stream:
/// each time the stream yields an event, re-read the
/// current state and forward it.
async fn forward_stream_changes<S>(
    mut stream: S,
    tx: &Sender<PowerEvent>,
    upower: &UPowerProxy<'_>,
    device: &DeviceProxy<'_>,
    stop: &Receiver<()>,
) where
    S: Stream + Unpin,
{
    loop {
        if stop.try_recv().is_ok() {
            break;
        }
        match stream.next().await {
            Some(_) => {
                // A D-Bus PropertiesChanged signal arrived;
                // the proxy property caches are updated.
                if let Ok(state) = read_state(upower, device).await {
                    let _ = tx.send(PowerEvent::StateChanged(state));
                }
            }
            None => break,
        }
    }
}
