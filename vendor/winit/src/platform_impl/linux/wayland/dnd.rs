//! Files dragged onto a window: `HoveredFile`, `DroppedFile` and
//! `HoveredFileCancelled`, as on Windows and X11. Patched in for AntarShare
//! (see PATCHED.md); winit 0.30 has no drag and drop on Wayland.
//!
//! On enter the offer's `text/uri-list` is read through the event loop (the
//! file manager writes it into a pipe); once it is complete the window gets
//! `HoveredFile` for each file, and after the drop `DroppedFile`.

use std::io::{BufRead, BufReader};
use std::path::PathBuf;

use sctk::data_device_manager::data_device::{DataDeviceData, DataDeviceHandler};
use sctk::data_device_manager::data_offer::{DataOfferHandler, DragOffer};
use sctk::data_device_manager::data_source::DataSourceHandler;
use sctk::data_device_manager::WritePipe;
use sctk::reexports::calloop::PostAction;
use sctk::reexports::client::protocol::wl_data_device::WlDataDevice;
use sctk::reexports::client::protocol::wl_data_device_manager::DndAction;
use sctk::reexports::client::protocol::wl_data_source::WlDataSource;
use sctk::reexports::client::protocol::wl_surface::WlSurface;
use sctk::reexports::client::{Connection, Proxy, QueueHandle};

use crate::event::WindowEvent;
use crate::platform_impl::wayland::state::WinitState;
use crate::platform_impl::wayland::{make_wid, WindowId};

const URI_LIST: &str = "text/uri-list";

/// The drag over one of our windows, from enter to drop or leave.
#[derive(Debug)]
pub struct Drag {
    /// Tells a finished read from an earlier drag apart from this one's.
    id: u64,
    window_id: WindowId,
    offer: DragOffer,
    /// `None` while the file list is still being read.
    paths: Option<Vec<PathBuf>>,
    dropped: bool,
}

impl WinitState {
    /// Ends the drag: cancels the hover if it never dropped.
    fn end_drag(&mut self) {
        if let Some(drag) = self.drag.take() {
            if !drag.dropped && drag.paths.as_ref().is_some_and(|p| !p.is_empty()) {
                self.events_sink.push_window_event(WindowEvent::HoveredFileCancelled, drag.window_id);
            }
            drag.offer.destroy();
        }
    }

    /// The list of files arrived.
    fn drag_read(&mut self, id: u64, paths: Vec<PathBuf>) {
        let Some(drag) = self.drag.as_mut().filter(|d| d.id == id) else {
            return;
        };
        self.dispatched_events = true;
        for path in &paths {
            self.events_sink.push_window_event(WindowEvent::HoveredFile(path.clone()), drag.window_id);
        }
        drag.paths = Some(paths);
        if drag.dropped {
            self.finish_drop();
        }
    }

    /// After the drop, with the file list read.
    fn finish_drop(&mut self) {
        let Some(drag) = self.drag.take() else {
            return;
        };
        for path in drag.paths.unwrap_or_default() {
            self.events_sink.push_window_event(WindowEvent::DroppedFile(path), drag.window_id);
        }
        drag.offer.finish();
        drag.offer.destroy();
    }
}

impl DataDeviceHandler for WinitState {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        data_device: &WlDataDevice,
        _x: f64,
        _y: f64,
        surface: &WlSurface,
    ) {
        self.end_drag();
        let Some(offer) = data_device.data::<DataDeviceData>().and_then(|d| d.drag_offer()) else {
            // A drag started inside this program: nothing to take.
            return;
        };
        if !offer.with_mime_types(|types| types.iter().any(|t| t == URI_LIST)) {
            offer.accept_mime_type(offer.serial, None);
            return;
        }
        offer.accept_mime_type(offer.serial, Some(URI_LIST.into()));
        offer.set_actions(DndAction::Copy, DndAction::Copy);
        let pipe = match offer.receive(URI_LIST.into()) {
            Ok(pipe) => pipe,
            Err(e) => {
                tracing::warn!("couldn't read the dragged files: {e}");
                return;
            },
        };

        self.drag_count += 1;
        let id = self.drag_count;
        let mut data = Vec::new();
        let read = self.loop_handle.insert_source(pipe, move |_, file, state| {
            // SAFETY: the file is only read, never closed here.
            let file = unsafe { file.get_mut() };
            let mut reader = BufReader::new(file);
            match reader.fill_buf() {
                Ok([]) => {
                    state.drag_read(id, parse_uri_list(&data));
                    PostAction::Remove
                },
                Ok(buf) => {
                    let n = buf.len();
                    data.extend_from_slice(buf);
                    reader.consume(n);
                    PostAction::Continue
                },
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => PostAction::Continue,
                Err(e) => {
                    tracing::warn!("couldn't read the dragged files: {e}");
                    state.drag_read(id, Vec::new());
                    PostAction::Remove
                },
            }
        });
        if let Err(e) = read {
            tracing::warn!("couldn't read the dragged files: {e}");
            return;
        }
        self.drag =
            Some(Drag { id, window_id: make_wid(surface), offer, paths: None, dropped: false });
    }

    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {
        // A drop is followed by a leave too; that drag ends in `finish_drop`.
        if self.drag.as_ref().is_some_and(|d| !d.dropped) {
            self.end_drag();
        }
    }

    fn motion(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice, _: f64, _: f64) {
    }

    fn selection(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {}

    fn drop_performed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {
        let Some(drag) = self.drag.as_mut() else {
            return;
        };
        drag.dropped = true;
        if drag.paths.is_some() {
            self.finish_drop();
        }
    }
}

impl DataOfferHandler for WinitState {
    fn source_actions(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        offer: &mut DragOffer,
        _: DndAction,
    ) {
        offer.set_actions(DndAction::Copy, DndAction::Copy);
    }

    fn selected_action(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &mut DragOffer,
        _: DndAction,
    ) {
    }
}

/// Needed by the data device's dispatch; this program offers no data.
impl DataSourceHandler for WinitState {
    fn accept_mime(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource, _: Option<String>) {}

    fn send_request(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlDataSource,
        _: String,
        _: WritePipe,
    ) {
    }

    fn cancelled(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {}

    fn dnd_dropped(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {}

    fn dnd_finished(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {}

    fn action(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource, _: DndAction) {}
}

sctk::delegate_data_device!(WinitState);

/// `file://` lines of a `text/uri-list` (RFC 2483) as paths: `#` lines are
/// comments, lines end in CR LF, a host name before the path is skipped.
fn parse_uri_list(data: &[u8]) -> Vec<PathBuf> {
    use std::os::unix::ffi::OsStringExt;

    data.split(|&b| b == b'\n')
        .map(|line| line.strip_suffix(b"\r").unwrap_or(line))
        .filter(|line| !line.starts_with(b"#"))
        .filter_map(|line| line.strip_prefix(b"file://"))
        .filter_map(|rest| rest.iter().position(|&b| b == b'/').map(|i| &rest[i..]))
        .map(|path| PathBuf::from(std::ffi::OsString::from_vec(percent_decode(path))))
        .collect()
}

fn percent_decode(text: &[u8]) -> Vec<u8> {
    let hex = |b: u8| (b as char).to_digit(16).map(|d| d as u8);
    let mut out = Vec::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        if text[i] == b'%' && i + 2 < text.len() {
            if let (Some(h), Some(l)) = (hex(text[i + 1]), hex(text[i + 2])) {
                out.push(h << 4 | l);
                i += 3;
                continue;
            }
        }
        out.push(text[i]);
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_uris_become_paths() {
        let list = b"# from the file manager\r\nfile:///home/a/My%20File.txt\r\nfile://host/tmp/x%25.log\r\nhttps://example.com/\r\n";
        assert_eq!(parse_uri_list(list), [
            PathBuf::from("/home/a/My File.txt"),
            PathBuf::from("/tmp/x%.log")
        ]);
        assert_eq!(percent_decode(b"%4"), b"%4");
    }
}
