//! Whether programs are answered, and where: nowhere until a person says so, and by nothing that can't be read.

#![allow(clippy::unwrap_used)]

use std::sync::{Arc, Mutex};

use mm_kernel::errors::{Fault, Problem};
use mm_mcp::door::{Choice, Door, USUAL_PORT};
use mm_mcp::ports::DoorDocument;

#[derive(Debug, Default)]
struct Kept(Mutex<Option<String>>);

impl DoorDocument for Kept {
    fn chosen(&self) -> Result<Option<String>, Fault> {
        Ok(self.0.lock().unwrap().clone())
    }

    fn choose(&self, text: &str) -> Result<(), Fault> {
        *self.0.lock().unwrap() = Some(text.to_owned());
        Ok(())
    }
}

#[test]
fn it_is_shut_until_a_person_opens_it_and_stays_as_they_left_it() {
    let kept = Arc::new(Kept::default());
    let door = Door::new(kept.clone());
    assert_eq!(door.choice().unwrap(), Choice { on: false, port: USUAL_PORT });
    let on = door.choice().unwrap().changed(Some(true), None).unwrap();
    door.choose(on).unwrap();
    let moved = Door::new(kept).choice().unwrap().changed(None, Some(9001)).unwrap();
    assert_eq!((on, moved), (Choice { on: true, port: USUAL_PORT }, Choice { on: true, port: 9001 }));
    assert_eq!(moved.changed(Some(false), None).unwrap(), Choice { on: false, port: 9001 });
}

#[test]
fn a_port_no_program_can_be_given_is_refused() {
    for port in [-1, 0, 80, 1023, 65_536, i64::MAX] {
        let Problem { said, .. } = Choice::default().changed(Some(true), Some(port)).unwrap_err();
        assert_eq!(said, "A port is a number from 1024 to 65535.", "{port}");
    }
    for port in [1024, 65_535] {
        assert_eq!(i64::from(Choice::default().changed(None, Some(port)).unwrap().port), port);
    }
}

#[test]
fn what_cant_be_read_opens_nothing() {
    for text in ["", "[]", "{}", r#"{"on": true}"#, r#"{"on": "yes", "port": 8722}"#, r#"{"on": true, "port": 80}"#] {
        let kept = Arc::new(Kept(Mutex::new(Some(text.to_owned()))));
        assert!(Door::new(kept).choice().is_err(), "{text}");
    }
}
