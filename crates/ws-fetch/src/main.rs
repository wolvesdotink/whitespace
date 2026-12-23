//! The fetch process: makes the one fetch that the Unix socket on its
//! standard input asks for, and ends. systemd starts one for each connection
//! of the hub, see `deploy/files/ws-fetch@.service`.

use std::io::{Result, stdin};
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;

fn main() -> Result<()> {
    let hub = UnixStream::from(stdin().as_fd().try_clone_to_owned()?);
    hub.set_nonblocking(true)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    // What breaks here is the hub's side: it went, or says so itself.
    let _ = runtime.block_on(async { ws_fetch::serve(hub.try_into()?).await });
    // A name that still resolves would hold the process.
    runtime.shutdown_background();
    Ok(())
}
