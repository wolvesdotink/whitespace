//! Entry point of `ws-transcode`. The unit that starts it for a connection
//! names ffmpeg, see the README.

#![expect(
    clippy::print_stderr,
    reason = "a command-line program: standard output is the connection"
)]

use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use ws_transcode::{Service, walls};

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1).map(PathBuf::from);
    let (Some(ffmpeg), None) = (args.next(), args.next()) else {
        eprintln!("usage: ws-transcode /path/to/ffmpeg");
        return ExitCode::from(2);
    };
    if !walls::stand() {
        eprintln!("ws-transcode: takes no job: another job or a network is in reach");
        let _ = io::stdout().write_all(b"HTTP/1.1 503 Service Unavailable\r\n\r\n");
        return ExitCode::FAILURE;
    }
    if let Err(end) = Service::new(ffmpeg).run(io::stdin(), io::stdout().lock()) {
        eprintln!("ws-transcode: {end}");
    }
    ExitCode::SUCCESS
}
