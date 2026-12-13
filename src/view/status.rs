//! The line under this device's own name: whether it can share now.

/// Worst first: not receiving at all beats having no network.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// The listener has no port (it couldn't be bound).
    CantReceive,
    /// No address on a network nearby devices can be on.
    NoNetwork,
    Ready,
}

/// `listen_port` is `Shared::listen_port` (0 when not listening);
/// `on_network` whether `discovery::on_local_network`.
pub fn status(listen_port: u16, on_network: bool) -> Status {
    match (listen_port, on_network) {
        (0, _) => Status::CantReceive,
        (_, false) => Status::NoNetwork,
        _ => Status::Ready,
    }
}

impl Status {
    pub fn text(self) -> &'static str {
        match self {
            Status::CantReceive => "Can't receive files",
            Status::NoNetwork => "Not connected to a network",
            Status::Ready => "Ready to share",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worst_first() {
        assert_eq!(status(0, false), Status::CantReceive);
        assert_eq!(status(41818, false), Status::NoNetwork);
        assert_eq!(status(41818, true), Status::Ready);
        assert_eq!(status(41818, true).text(), "Ready to share");
    }
}
