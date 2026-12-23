//! The hub's end of the connection while a job goes on: it hears every few
//! seconds that the service works, and a job ends when it no longer listens.

use std::io::{self, Read, Write};
use std::thread;
use std::time::{Duration, Instant};

use ws_transcode_http::{Frame, GivenUp};

use crate::{End, Service};

/// The wait between two looks at what goes on.
const LOOK: Duration = Duration::from_millis(20);

pub(crate) struct Answer<'a, W> {
    output: W,
    service: &'a Service,
    started: Instant,
    /// When the hub last heard something.
    heard: Instant,
}

impl<'a, W: Write> Answer<'a, W> {
    pub fn new(output: W, service: &'a Service) -> Self {
        let started = Instant::now();
        Self {
            output,
            service,
            started,
            heard: started,
        }
    }

    pub fn send(&mut self, mut bytes: impl Read) -> Result<(), End> {
        self.heard = Instant::now();
        let sent = io::copy(&mut bytes, &mut self.output).and_then(|_| self.output.flush());
        sent.map_err(|_| End::Gone)
    }

    /// Looks until there is something. Ends when the hub is gone or the job
    /// took too long.
    pub fn until<T>(&mut self, mut look: impl FnMut() -> Option<T>) -> Result<T, End> {
        loop {
            if let Some(found) = look() {
                return Ok(found);
            }
            if self.started.elapsed() >= self.service.limit {
                return Err(End::GivenUp(GivenUp::OverLimit));
            }
            if self.heard.elapsed() >= self.service.working {
                self.send(&Frame::Working.head()[..])?;
            }
            thread::sleep(LOOK);
        }
    }

    /// What `work` gives, which a thread does. It starts no process.
    pub fn during<T: Send + 'static>(
        &mut self,
        work: impl FnOnce() -> Result<T, End> + Send + 'static,
    ) -> Result<T, End> {
        let work = thread::spawn(work);
        self.until(|| work.is_finished().then_some(()))?;
        work.join().unwrap_or(Err(End::GivenUp(GivenUp::Fault)))
    }
}
