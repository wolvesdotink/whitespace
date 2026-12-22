//! The store of a device: a map in place of a database, whose write is one
//! step.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use ws_mls::{Changes, RecordName, Records, StateError};

#[derive(Clone, Default)]
pub struct Disk(pub Rc<RefCell<BTreeMap<RecordName, Vec<u8>>>>);

impl Records for Disk {
    fn read(&self, name: &RecordName) -> Result<Option<Vec<u8>>, StateError> {
        Ok(self.0.borrow().get(name).cloned())
    }
}

impl Disk {
    pub fn write(&self, changes: &Changes) {
        let mut records = self.0.borrow_mut();
        for (name, value) in changes.iter() {
            match value {
                Some(value) => records.insert(*name, value.to_vec()),
                None => records.remove(name),
            };
        }
    }
}
