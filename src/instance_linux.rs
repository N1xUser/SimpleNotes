//! Single-instance lock on Linux: an abstract Unix socket owned by this user.
//! The kernel releases it when the process exits, even after a crash or kill,
//! and the same socket carries requests from later launches to the running one.
use std::{
    io::{self, Read, Write},
    os::{
        linux::net::SocketAddrExt,
        unix::{
            fs::MetadataExt,
            net::{SocketAddr, UnixListener, UnixStream},
        },
    },
};

/// Abstract sockets are shared by every user in the network namespace, so the
/// name includes the user id.
pub fn name() -> String {
    let uid = std::fs::metadata("/proc/self")
        .map(|m| m.uid())
        .unwrap_or(0);
    format!("SimpleNotes.SingleInstance.{uid}")
}

pub struct Instance(UnixListener);

impl Instance {
    pub fn acquire(name: &str) -> io::Result<Option<Self>> {
        let address = SocketAddr::from_abstract_name(name.as_bytes())?;
        match UnixListener::bind_addr(&address) {
            Ok(listener) => Ok(Some(Self(listener))),
            Err(e) if e.kind() == io::ErrorKind::AddrInUse => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Calls `handle` on a background thread for every request received.
    pub fn listen(self, handle: impl Fn(String) + Send + 'static) {
        std::thread::spawn(move || {
            for stream in self.0.incoming().flatten() {
                let mut request = String::new();
                if stream
                    .take(256)
                    .read_to_string(&mut request)
                    .is_ok_and(|n| n > 0)
                {
                    handle(request.trim().to_owned());
                }
            }
        });
    }
}

/// Sends a request to the instance that owns `name`.
pub fn notify(name: &str, request: &str) -> io::Result<()> {
    let address = SocketAddr::from_abstract_name(name.as_bytes())?;
    let mut stream = UnixStream::connect_addr(&address)?;
    stream.write_all(request.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn second_process_child() {
        if let Ok(name) = std::env::var("SIMPLENOTES_INSTANCE_TEST") {
            assert!(Instance::acquire(&name).unwrap().is_none());
            notify(&name, "settings").unwrap();
        }
    }
    #[test]
    fn excludes_second_process_forwards_requests_and_releases_on_exit() {
        let name = format!("SimpleNotes.TestInstance.{}", std::process::id());
        let owner = Instance::acquire(&name).unwrap().unwrap();
        let (sender, receiver) = std::sync::mpsc::channel();
        owner.listen(move |request| sender.send(request).unwrap());
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "instance::tests::second_process_child"])
            .env("SIMPLENOTES_INSTANCE_TEST", &name)
            .stdout(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success());
        let request = receiver
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        assert_eq!(request, "settings");
        let child = format!("{name}.child");
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "instance::tests::lock_holder_child"])
            .env("SIMPLENOTES_LOCK_HOLDER", &child)
            .stdout(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success());
        // The lock of a process that has exited is free again.
        assert!(Instance::acquire(&child).unwrap().is_some());
    }
    #[test]
    fn lock_holder_child() {
        if let Ok(name) = std::env::var("SIMPLENOTES_LOCK_HOLDER") {
            let lock = Instance::acquire(&name).unwrap().unwrap();
            std::mem::forget(lock);
            std::process::exit(0);
        }
    }
}
