//! Writes the first inputs of each target to the folder it is given: the
//! vectors and the fixtures of the tests, and a few new MLS messages.

use std::fs;
use std::path::Path;

use serde_json::Value;
use ws_fuzz::Scene;

/// The strings in `value` that are an envelope in hexadecimal, each as its
/// structure code and its payload.
fn envelopes(value: &Value, found: &mut Vec<Vec<u8>>) {
    match value {
        Value::Array(values) => values.iter().for_each(|value| envelopes(value, found)),
        Value::Object(values) => values.values().for_each(|value| envelopes(value, found)),
        Value::String(text) if text.starts_with("77737370") => {
            let byte = |at: usize| u8::from_str_radix(text.get(at..at + 2)?, 16).ok();
            let bytes: Vec<u8> = (0..text.len()).step_by(2).map_while(byte).collect();
            if let (Some(&code), Some(len)) = (bytes.get(5), bytes.get(38..42)) {
                let len = u32::from_be_bytes(len.try_into().expect("4 bytes")) as usize;
                let payload = bytes[42..].iter().take(len);
                found.push([code].iter().chain(payload).copied().collect());
            }
        }
        _ => {}
    }
}

fn main() {
    let out = std::env::args().nth(1).expect("a folder");
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("../crates");
    let write = |target: &str, inputs: Vec<Vec<u8>>| {
        assert!(!inputs.is_empty(), "nothing for {target}");
        let folder = Path::new(&out).join(target);
        fs::create_dir_all(&folder).expect("make a folder");
        for (n, input) in inputs.iter().enumerate() {
            fs::write(folder.join(format!("seed-{n}")), input).expect("write an input");
        }
    };
    let files = |folder: &str, endings: &[&str]| -> Vec<Vec<u8>> {
        let files = fs::read_dir(crates.join(folder)).expect("a folder of tests");
        files
            .map(|file| file.expect("a file").path())
            .filter(|path| {
                endings
                    .iter()
                    .any(|end| path.extension().is_some_and(|e| e == *end))
            })
            .map(|path| fs::read(path).expect("read a file"))
            .collect()
    };

    let mut found = Vec::new();
    for vectors in files("ws-protocol/tests/vectors", &["json"]) {
        envelopes(&serde_json::from_slice(&vectors).expect("JSON"), &mut found);
    }
    let of = |codes: &[u8]| -> Vec<Vec<u8>> {
        let of = found.iter().filter(|input| codes.contains(&input[0]));
        of.cloned().collect()
    };
    write("storage", of(&[1, 2]));
    write("post", of(&[32, 34, 64]));
    write(
        "video",
        files("ws-video/tests/fixtures", &["mp4", "mov", "m4a"]),
    );
    // The first byte says that it is a JPEG.
    let photos = files("ws-imaging/tests/fixtures", &["jpg"]);
    write(
        "image",
        photos
            .iter()
            .map(|photo| [&[0u8][..], &photo[..]].concat())
            .collect(),
    );
    write("mls", Scene::new().inputs());
}
