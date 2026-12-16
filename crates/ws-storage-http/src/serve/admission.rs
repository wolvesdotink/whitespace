//! The admission of transport calls on one connection, as a state machine
//! with no I/O, no lock and no clock in it.
//!
//! [`TrackedIo`](super::TrackedIo), the end signal's callback and the
//! [`DownloadTicket`](super::DownloadTicket) only call into it. Every
//! method that takes `&mut self` runs with the connection's gate held;
//! [`DownloadCell::request_end`] is the one input that runs without it.
//!
//! # Inputs
//!
//! - [`watch`](Admission::watch): the router starts to watch a download.
//! - [`DownloadCell::request_end`]: the download's end signal is set. The
//!   callback calls it first, before it waits for anything.
//! - [`settle`](Admission::settle): the setter got the gate after that.
//! - [`admit`](Admission::admit): a write, vectored write, flush or
//!   shutdown asks to reach the transport.
//! - [`flushed`](Admission::flushed): an admitted flush returned and the
//!   transport took every byte the server had. A write that returned, or
//!   a flush that did not drain, changes nothing here.
//! - [`ticket_dropped`](Admission::ticket_dropped): the body yielded its
//!   last chunk and dropped its ticket, or the body went early.
//! - [`closed`](Admission::closed): the transport is gone.
//! - [`stalled`](Admission::stalled): a download's bytes waited too long.
//! - [`abort`](Admission::abort): the owner closes the connection.
//!
//! A download completes on [`flushed`](Admission::flushed) or
//! [`closed`](Admission::closed) after its ticket dropped.
//!
//! # Invariant
//!
//! 1. While some download has a request to end that came while it was
//!    active, and it is not completed, [`admit`](Admission::admit) refuses.
//!    The refusal ends every such download and aborts the connection.
//! 2. A request to end a completed download changes nothing.
//! 3. [`settle`](Admission::settle) waits for nothing but the gate, and
//!    after it returns for an active download, nothing is admitted.
//! 4. Once the connection is aborted or closed, nothing is admitted.
//!
//! The gate is held for the whole of each admitted transport call, so no
//! input that takes the gate comes between an admission and the return of
//! its call. `tests::every_interleaving_keeps_the_invariant` enumerates
//! the inputs for one and for two downloads and checks each schedule
//! against a reference.
//!
//! # Why a request is never missed
//!
//! The request is a sequentially consistent store, and each admission
//! loads the request of every active download with a sequentially
//! consistent load while it holds the gate. All of those operations fall
//! into one total order. An admission whose load comes after the store in
//! that order sees the request and refuses. An admission whose load comes
//! before it was admitted before the signal was set, and holds the gate
//! until its call returned; the setter takes the gate next, so it returns
//! only after that call returned. Nothing of the provider reports the
//! signal as set before the callback returned, so no observer can see the
//! signal set and then see a later admission granted.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

/// Where a download stands on its connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Stage {
    /// Its bytes may still go to the transport.
    Active,
    /// The transport took its last byte, or closed after its body ended.
    Completed,
    /// The connection was closed for its end signal.
    EndedBySignal,
    /// The connection was closed because its bytes waited too long.
    Stalled,
}

impl Stage {
    fn from_u8(value: u8) -> Self {
        match value {
            0 => Self::Active,
            1 => Self::Completed,
            2 => Self::EndedBySignal,
            _ => Self::Stalled,
        }
    }
}

/// What the end signal's callback, the ticket and the connection share of
/// one download.
#[derive(Debug)]
pub(crate) struct DownloadCell {
    /// Set by the end signal's callback before it takes the gate.
    requested: AtomicBool,
    /// Changes only while the gate is held, and only from
    /// [`Stage::Active`]. The gate orders every access, so it needs no
    /// ordering of its own.
    stage: AtomicU8,
}

impl DownloadCell {
    fn new() -> Self {
        Self {
            requested: AtomicBool::new(false),
            stage: AtomicU8::new(Stage::Active as u8),
        }
    }

    /// Asks the connection to end this download. Runs without the gate,
    /// before the setter waits for anything, see the module
    /// documentation.
    pub(crate) fn request_end(&self) {
        self.requested.store(true, Ordering::SeqCst);
    }

    fn is_requested(&self) -> bool {
        self.requested.load(Ordering::SeqCst)
    }

    /// The download's stage. Call it with the gate held.
    pub(crate) fn stage(&self) -> Stage {
        Stage::from_u8(self.stage.load(Ordering::Relaxed))
    }

    /// Moves an active download to `to`. Returns whether it was active.
    fn end(&self, to: Stage) -> bool {
        self.stage
            .compare_exchange(
                Stage::Active as u8,
                to as u8,
                Ordering::Relaxed,
                Ordering::Relaxed,
            )
            .is_ok()
    }
}

/// An active download, with what it holds once its ticket dropped.
struct Entry<T> {
    cell: Arc<DownloadCell>,
    tail: Option<T>,
}

/// The answer to [`Admission::admit`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Admit {
    /// The call may reach the transport.
    Granted,
    /// Refused: the connection was aborted or closed before.
    Refused,
    /// Refused, and the connection is aborted from now on: wake its owner.
    Aborted,
}

/// The answer to [`Admission::settle`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Settled {
    /// The connection is aborted from now on: wake its owner.
    pub(crate) aborted: bool,
    /// The connection was closed for this download's end signal.
    pub(crate) ended: bool,
}

/// The admission state of one connection. `T` is what a download holds
/// until it completed, dropped by the caller once the gate is free.
pub(crate) struct Admission<T> {
    aborted: bool,
    closed: bool,
    active: Vec<Entry<T>>,
}

impl<T> Default for Admission<T> {
    fn default() -> Self {
        Self {
            aborted: false,
            closed: false,
            active: Vec::new(),
        }
    }
}

impl<T> Admission<T> {
    /// Whether the connection is aborted.
    pub(crate) fn is_aborted(&self) -> bool {
        self.aborted
    }

    /// Starts to watch a download. It is active from now on.
    pub(crate) fn watch(&mut self) -> Arc<DownloadCell> {
        let cell = Arc::new(DownloadCell::new());
        self.active.push(Entry {
            cell: Arc::clone(&cell),
            tail: None,
        });
        cell
    }

    fn remove(&mut self, cell: &Arc<DownloadCell>) -> Option<T> {
        let index = self
            .active
            .iter()
            .position(|entry| Arc::ptr_eq(&entry.cell, cell))?;
        #[cfg_attr(
            not(test),
            expect(
                clippy::disallowed_methods,
                reason = "index comes from position over this vector"
            )
        )]
        let entry = self.active.swap_remove(index);
        entry.tail
    }

    /// Marks the connection aborted. Returns whether it was not before.
    pub(crate) fn abort(&mut self) -> bool {
        !std::mem::replace(&mut self.aborted, true)
    }

    /// Whether a transport call may start. Every download whose end was
    /// requested while it is active, and that its setter has not settled
    /// yet, ends here. Returns what those downloads held, to be dropped
    /// once the gate is free.
    pub(crate) fn admit(&mut self) -> (Admit, Vec<T>) {
        if self.aborted || self.closed {
            return (Admit::Refused, Vec::new());
        }
        let mut tails = Vec::new();
        let mut ended = false;
        self.active.retain_mut(|entry| {
            if !entry.cell.is_requested() {
                return true;
            }
            entry.cell.end(Stage::EndedBySignal);
            tails.extend(entry.tail.take());
            ended = true;
            false
        });
        if ended {
            self.aborted = true;
            (Admit::Aborted, tails)
        } else {
            (Admit::Granted, tails)
        }
    }

    /// An admitted flush drained the server's buffer into the transport:
    /// every download whose ticket dropped completes. Returns what they
    /// held.
    pub(crate) fn flushed(&mut self) -> Vec<T> {
        self.complete_held()
    }

    fn complete_held(&mut self) -> Vec<T> {
        let mut tails = Vec::new();
        self.active.retain_mut(|entry| match entry.tail.take() {
            Some(tail) => {
                entry.cell.end(Stage::Completed);
                tails.push(tail);
                false
            }
            None => true,
        });
        tails
    }

    /// The transport is gone. Every download whose ticket dropped
    /// completes. Returns what they held.
    pub(crate) fn closed(&mut self) -> Vec<T> {
        self.closed = true;
        self.complete_held()
    }

    /// A download's ticket dropped with `tail`. Returns `tail` if it is to
    /// be dropped at once: the transport is gone, or the download is no
    /// longer active.
    pub(crate) fn ticket_dropped(&mut self, cell: &Arc<DownloadCell>, tail: T) -> Option<T> {
        if cell.stage() != Stage::Active {
            return Some(tail);
        }
        if self.closed {
            cell.end(Stage::Completed);
            self.remove(cell);
            return Some(tail);
        }
        match self
            .active
            .iter_mut()
            .find(|entry| Arc::ptr_eq(&entry.cell, cell))
        {
            Some(entry) => {
                entry.tail = Some(tail);
                None
            }
            None => Some(tail),
        }
    }

    /// The setter of a download's end signal holds the gate, after it
    /// called [`DownloadCell::request_end`]. Returns what the download
    /// held, to be dropped once the gate is free.
    pub(crate) fn settle(&mut self, cell: &Arc<DownloadCell>) -> (Settled, Option<T>) {
        if cell.end(Stage::EndedBySignal) {
            let tail = self.remove(cell);
            let settled = Settled {
                aborted: self.abort(),
                ended: true,
            };
            (settled, tail)
        } else {
            let settled = Settled {
                aborted: false,
                ended: cell.stage() == Stage::EndedBySignal,
            };
            (settled, None)
        }
    }

    /// A download's bytes waited too long for the transport. Returns
    /// whether the connection is aborted from now on, and what the
    /// download held, to be dropped once the gate is free.
    pub(crate) fn stalled(&mut self, cell: &Arc<DownloadCell>) -> (bool, Option<T>) {
        if cell.end(Stage::Stalled) {
            let tail = self.remove(cell);
            (self.abort(), tail)
        } else {
            (false, None)
        }
    }
}

#[cfg(test)]
mod tests {
    //! Every schedule of the inputs, for one download and for two
    //! pipelined downloads on one connection, checked against a reference
    //! that says what each input must do, and against the invariant.
    //!
    //! The inputs and the reference state are finite, and the outcome of
    //! an input depends only on the state it meets, so a search over the
    //! reachable states that tries every enabled input in each of them
    //! checks every schedule of any length. The test also counts how many
    //! schedules of up to [`DEPTH`] inputs that covers.

    use std::collections::{HashMap, HashSet, VecDeque};

    use super::*;

    /// The length up to which the test counts schedules.
    const DEPTH: usize = 12;

    /// A transport call, as the server asks for it.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    enum Call {
        Write,
        Flush,
        Shutdown,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    enum Input {
        /// The router starts to watch download `d`.
        Watch(usize),
        /// The end signal of `d` is set: its callback makes the request.
        Request(usize),
        /// The setter of `d`'s signal got the gate.
        Settle(usize),
        /// The server asks for a transport call.
        Admit(Call),
        /// The admitted call returned. `drained` only for a flush that
        /// took every byte the server had.
        Return { drained: bool },
        /// The body of `d` yielded its last chunk, or went early, and
        /// dropped its ticket.
        TicketDropped(usize),
        /// The transport is gone.
        Close,
        /// The bytes of `d` waited too long.
        Stall(usize),
        /// The owner closes the connection.
        Abort,
    }

    /// What the reference knows of one download.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
    struct Ref {
        watched: bool,
        requested: bool,
        /// The request came while the download was active.
        requested_while_active: bool,
        settled: bool,
        dropped: bool,
        stall_tried: bool,
        completed: bool,
        ended: bool,
        stalled: bool,
    }

    impl Ref {
        fn active(&self) -> bool {
            self.watched && !self.completed && !self.ended && !self.stalled
        }
    }

    /// The reference state of a connection: everything that decides what
    /// an input must do.
    #[derive(Debug, Clone, PartialEq, Eq, Hash)]
    struct State {
        downloads: Vec<Ref>,
        call: Option<Call>,
        closed: bool,
        aborted: bool,
        abort_tried: bool,
    }

    impl State {
        fn new(downloads: usize) -> Self {
            Self {
                downloads: vec![Ref::default(); downloads],
                call: None,
                closed: false,
                aborted: false,
                abort_tried: false,
            }
        }

        /// The inputs that may come next. An input that takes the gate
        /// cannot come while an admitted call holds it; the request to
        /// end a download takes no gate.
        fn enabled(&self) -> Vec<Input> {
            let mut inputs = Vec::new();
            for (d, r) in self.downloads.iter().enumerate() {
                if r.watched && !r.requested {
                    inputs.push(Input::Request(d));
                }
            }
            match self.call {
                Some(Call::Flush) => {
                    inputs.push(Input::Return { drained: true });
                    inputs.push(Input::Return { drained: false });
                }
                Some(_) => inputs.push(Input::Return { drained: false }),
                None => {
                    for (d, r) in self.downloads.iter().enumerate() {
                        // Pipelined answers start in order.
                        if !r.watched && (d == 0 || self.downloads[d - 1].watched) {
                            inputs.push(Input::Watch(d));
                        }
                        if r.requested && !r.settled {
                            inputs.push(Input::Settle(d));
                        }
                        if r.watched && !r.dropped {
                            inputs.push(Input::TicketDropped(d));
                        }
                        if r.watched && !r.stall_tried {
                            inputs.push(Input::Stall(d));
                        }
                    }
                    for call in [Call::Write, Call::Flush, Call::Shutdown] {
                        inputs.push(Input::Admit(call));
                    }
                    if !self.closed {
                        inputs.push(Input::Close);
                    }
                    if !self.abort_tried {
                        inputs.push(Input::Abort);
                    }
                }
            }
            inputs
        }
    }

    /// The machine under test, its reference, and what the outputs were.
    struct World {
        machine: Admission<usize>,
        cells: Vec<Option<Arc<DownloadCell>>>,
        state: State,
        /// How often each download's tail was handed back.
        released: Vec<usize>,
        /// How often each download's setter reported that the connection
        /// closed for its signal.
        ended_reports: Vec<usize>,
    }

    impl World {
        fn new(downloads: usize) -> Self {
            Self {
                machine: Admission::default(),
                cells: vec![None; downloads],
                state: State::new(downloads),
                released: vec![0; downloads],
                ended_reports: vec![0; downloads],
            }
        }

        fn cell(&self, d: usize) -> &Arc<DownloadCell> {
            self.cells[d].as_ref().expect("a watched download")
        }

        fn release(&mut self, tails: impl IntoIterator<Item = usize>) -> Vec<usize> {
            let mut tails: Vec<usize> = tails.into_iter().collect();
            tails.sort_unstable();
            for &d in &tails {
                self.released[d] += 1;
                assert_eq!(self.released[d], 1, "the tail of {d} came back twice");
            }
            tails
        }

        /// Completes, in the reference, every active download whose ticket
        /// dropped, and returns them.
        fn complete_held(&mut self) -> Vec<usize> {
            let mut done = Vec::new();
            for (d, r) in self.state.downloads.iter_mut().enumerate() {
                if r.dropped && r.active() {
                    r.completed = true;
                    done.push(d);
                }
            }
            done
        }

        /// Applies `input` to the machine and the reference, and checks
        /// the machine's outputs and the invariant.
        fn apply(&mut self, input: Input) {
            let aborted_before = self.machine.is_aborted();
            match input {
                Input::Watch(d) => {
                    self.cells[d] = Some(self.machine.watch());
                    self.state.downloads[d].watched = true;
                }
                Input::Request(d) => {
                    let r = &mut self.state.downloads[d];
                    r.requested = true;
                    r.requested_while_active = r.active();
                    self.cell(d).request_end();
                    // Invariant 2, and the request takes no gate: it
                    // changes nothing but the cell.
                    assert_eq!(self.machine.is_aborted(), aborted_before);
                }
                Input::Settle(d) => {
                    let r = self.state.downloads[d];
                    let ending = r.active();
                    let cell = Arc::clone(self.cell(d));
                    let (settled, tail) = self.machine.settle(&cell);
                    let r = &mut self.state.downloads[d];
                    r.settled = true;
                    if ending {
                        r.ended = true;
                    }
                    let expect_ended = r.ended;
                    let expect_tail = ending && r.dropped;
                    // Invariant 2: a request that met a completed download
                    // ends nothing and aborts nothing.
                    if !r.requested_while_active {
                        assert!(!settled.ended && !settled.aborted, "{input:?}");
                    }
                    assert_eq!(settled.ended, expect_ended, "{input:?}");
                    assert_eq!(settled.aborted, ending && !self.state.aborted);
                    if ending {
                        self.state.aborted = true;
                    }
                    if settled.ended {
                        self.ended_reports[d] += 1;
                    }
                    let tails = self.release(tail);
                    assert_eq!(tails, if expect_tail { vec![d] } else { vec![] });
                }
                Input::Admit(call) => {
                    let pending: Vec<usize> = (0..self.state.downloads.len())
                        .filter(|&d| {
                            let r = self.state.downloads[d];
                            r.active() && r.requested
                        })
                        .collect();
                    let (admit, tails) = self.machine.admit();
                    let tails = self.release(tails);
                    if self.state.closed || self.state.aborted {
                        // Invariant 4.
                        assert_eq!(admit, Admit::Refused, "{input:?}");
                        assert!(tails.is_empty());
                    } else if !pending.is_empty() {
                        // Invariant 1.
                        assert_eq!(admit, Admit::Aborted, "{input:?}");
                        let mut held = Vec::new();
                        for &d in &pending {
                            let r = &mut self.state.downloads[d];
                            assert!(r.requested_while_active);
                            r.ended = true;
                            if r.dropped {
                                held.push(d);
                            }
                        }
                        assert_eq!(tails, held);
                        self.state.aborted = true;
                    } else {
                        assert_eq!(admit, Admit::Granted, "{input:?}");
                        assert!(tails.is_empty());
                        self.state.call = Some(call);
                    }
                }
                Input::Return { drained } => {
                    self.state.call = None;
                    if drained {
                        let done = self.complete_held();
                        let tails = self.machine.flushed();
                        assert_eq!(self.release(tails), done);
                    }
                }
                Input::TicketDropped(d) => {
                    let r = self.state.downloads[d];
                    let at_once = !r.active() || self.state.closed;
                    let cell = Arc::clone(self.cell(d));
                    let tail = self.machine.ticket_dropped(&cell, d);
                    let r = &mut self.state.downloads[d];
                    r.dropped = true;
                    if r.active() && self.state.closed {
                        r.completed = true;
                    }
                    let tails = self.release(tail);
                    assert_eq!(tails, if at_once { vec![d] } else { vec![] });
                }
                Input::Close => {
                    self.state.closed = true;
                    let done = self.complete_held();
                    let tails = self.machine.closed();
                    assert_eq!(self.release(tails), done);
                }
                Input::Stall(d) => {
                    let r = self.state.downloads[d];
                    let ending = r.active();
                    let cell = Arc::clone(self.cell(d));
                    let (aborted, tail) = self.machine.stalled(&cell);
                    let r = &mut self.state.downloads[d];
                    r.stall_tried = true;
                    if ending {
                        r.stalled = true;
                    }
                    let expect_tail = ending && r.dropped;
                    assert_eq!(aborted, ending && !self.state.aborted);
                    if ending {
                        self.state.aborted = true;
                    }
                    let tails = self.release(tail);
                    assert_eq!(tails, if expect_tail { vec![d] } else { vec![] });
                }
                Input::Abort => {
                    self.state.abort_tried = true;
                    assert_eq!(self.machine.abort(), !self.state.aborted);
                    self.state.aborted = true;
                }
            }
            self.check();
        }

        /// What must hold in every state.
        fn check(&self) {
            assert_eq!(self.machine.is_aborted(), self.state.aborted);
            // Once aborted, it stays aborted.
            for (d, r) in self.state.downloads.iter().enumerate() {
                if let Some(cell) = &self.cells[d] {
                    let expected = if r.completed {
                        Stage::Completed
                    } else if r.ended {
                        Stage::EndedBySignal
                    } else if r.stalled {
                        Stage::Stalled
                    } else {
                        Stage::Active
                    };
                    assert_eq!(cell.stage(), expected, "download {d}: {:?}", self.state);
                }
                // A download is reported ended for its signal at most once,
                // and only if its signal ended it.
                assert!(self.ended_reports[d] <= 1);
                if self.ended_reports[d] == 1 {
                    assert!(r.ended && r.requested_while_active);
                }
                // A tail comes back once the download is no longer active,
                // and only then.
                if r.dropped {
                    assert_eq!(
                        self.released[d],
                        usize::from(!r.active()),
                        "{:?}",
                        self.state
                    );
                }
                // Invariant 3: the setter waits for nothing but the gate,
                // which the call in progress gives back at its return.
                if r.requested && !r.settled {
                    let next = self.state.enabled();
                    assert!(
                        next.contains(&Input::Settle(d))
                            || next.contains(&Input::Return { drained: false })
                    );
                }
            }
            // Every download ended for its signal had its setter report
            // it, once it settled.
            for (d, r) in self.state.downloads.iter().enumerate() {
                if r.settled && r.ended && r.requested_while_active {
                    assert_eq!(self.ended_reports[d], 1);
                }
            }
        }
    }

    fn replay(downloads: usize, path: &[Input]) -> World {
        let mut world = World::new(downloads);
        for &input in path {
            world.apply(input);
        }
        world
    }

    /// Explores every reachable state, tries every enabled input in each,
    /// and returns how many states there are and how many schedules of up
    /// to `DEPTH` inputs they cover.
    fn explore(downloads: usize) -> (usize, u128) {
        let start = State::new(downloads);
        let mut edges: HashMap<State, Vec<State>> = HashMap::new();
        let mut seen = HashSet::from([start.clone()]);
        let mut queue = VecDeque::from([(start.clone(), Vec::new())]);
        while let Some((state, path)) = queue.pop_front() {
            let mut next_states = Vec::new();
            for input in state.enabled() {
                let mut path: Vec<Input> = path.clone();
                path.push(input);
                let world = replay(downloads, &path);
                next_states.push(world.state.clone());
                if seen.insert(world.state.clone()) {
                    queue.push_back((world.state, path));
                }
            }
            edges.insert(state, next_states);
        }
        // Schedules of exactly n inputs from each state, then summed.
        let mut ways: HashMap<&State, u128> = edges.keys().map(|s| (s, 1)).collect();
        let mut total = 1u128;
        for _ in 0..DEPTH {
            let next: HashMap<&State, u128> = edges
                .iter()
                .map(|(s, to)| (s, to.iter().map(|t| ways[t]).sum()))
                .collect();
            ways = next;
            total += ways[&start];
        }
        (seen.len(), total)
    }

    #[test]
    fn every_interleaving_keeps_the_invariant() {
        let (states, schedules) = explore(1);
        println!("one download: {states} states, {schedules} schedules of up to {DEPTH} inputs");
        assert_eq!(states, 173);
        let (states, schedules) = explore(2);
        println!("two downloads: {states} states, {schedules} schedules of up to {DEPTH} inputs");
        assert_eq!(states, 4609);
    }

    /// The schedule of S28 on the machine alone: a write is admitted, the
    /// signal makes its request during the call, the write returns, and
    /// the next write is refused before the setter got the gate.
    #[test]
    fn a_request_during_a_call_refuses_the_next_call() {
        let mut world = World::new(1);
        for input in [
            Input::Watch(0),
            Input::Admit(Call::Write),
            Input::Request(0),
            Input::Return { drained: false },
        ] {
            world.apply(input);
        }
        assert_eq!(world.machine.admit().0, Admit::Aborted);
    }
}
