//! What the hub reads of the messages of a group: the first byte says which
//! call gets the rest. One call for each input, since the group is read anew
//! for each, and that takes far longer than the rest.

#![no_main]

use libfuzzer_sys::fuzz_target;
use ws_fuzz::Scene;
use ws_fuzz::support::{NOW, hub::key_id};
use ws_mls::{HubGroup, verify_key_package};

thread_local!(static SCENE: Scene = Scene::new());

fuzz_target!(|data: &[u8]| {
    let Some((&call, bytes)) = data.split_first() else {
        return;
    };
    SCENE.with(|scene| {
        let group = || HubGroup::from_bytes(&scene.group).expect("the stored group");
        let answer = scene.alice.device_key_answer();
        match call % 6 {
            0 => drop(verify_key_package(
                &scene.alice.provider,
                bytes,
                &answer,
                NOW,
            )),
            1 => drop(HubGroup::create(&answer, bytes, &scene.tree, NOW)),
            2 => drop(HubGroup::create(&answer, &scene.info, bytes, NOW)),
            3 => drop(HubGroup::check_application(&Scene::GROUP, 1, bytes)),
            4 => drop(group().leave(&key_id(&scene.alice), &[bytes])),
            _ => drop(group().check_commit(&answer, bytes, None, NOW)),
        }
    });
});
