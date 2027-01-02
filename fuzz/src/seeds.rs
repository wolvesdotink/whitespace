//! Writes the first inputs of each target to the folder it is given: the
//! vectors and the fixtures of the tests, and a few new MLS messages.

use std::fs;
use std::path::Path;

use serde_json::Value;
use ws_fuzz::Scene;
use ws_fuzz::protocol::unhex;

/// The structure code of an envelope and its payload.
fn payload(envelope: &[u8]) -> Option<Vec<u8>> {
    let code = envelope.get(5)?;
    let len = u32::from_be_bytes(envelope.get(38..42)?.try_into().ok()?) as usize;
    let payload = envelope[42..].iter().take(len);
    Some([code].into_iter().chain(payload).copied().collect())
}

/// The strings in `value` that are an envelope in hexadecimal, each as its
/// structure code and its payload.
fn envelopes(value: &Value, found: &mut Vec<Vec<u8>>) {
    match value {
        Value::Array(values) => values.iter().for_each(|value| envelopes(value, found)),
        Value::Object(values) => values.values().for_each(|value| envelopes(value, found)),
        Value::String(text) if text.starts_with("77737370") => {
            let byte = |at: usize| u8::from_str_radix(text.get(at..at + 2)?, 16).ok();
            let bytes: Vec<u8> = (0..text.len()).step_by(2).map_while(byte).collect();
            found.extend(payload(&bytes));
        }
        _ => {}
    }
}

/// The strings under `key` in each case of the list `cases`.
fn strings<'a>(vectors: &'a Value, cases: &str, key: &'a str) -> impl Iterator<Item = &'a str> {
    let cases = vectors[cases].as_array().expect("a list of cases");
    cases.iter().flat_map(move |case| match &case[key] {
        Value::Array(texts) => texts.iter().filter_map(Value::as_str).collect(),
        text => Vec::from_iter(text.as_str()),
    })
}

/// `bytes` after the byte that says what they are.
fn after(code: u8, bytes: &[u8]) -> Vec<u8> {
    [&[code], bytes].concat()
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
    let vectors = |name: &str| -> Value {
        let file = crates.join(format!("ws-protocol/tests/vectors/{name}-v1.json"));
        serde_json::from_slice(&fs::read(file).expect("read a file")).expect("JSON")
    };
    let mut identity = of(&[16, 17, 18, 19, 21, 23, 24, 27, 28, 29, 30]);
    // The target gives a change the layout of a replacement.
    let changes = of(&[24]).into_iter();
    identity.extend(changes.map(|input| after(20, &input[1..])));
    let signed = vectors("identity");
    let queries = strings(&signed, "queries", "raw");
    identity.extend(queries.map(|text| after(0, text.as_bytes())));
    let headers = strings(&signed, "requests", "headers");
    identity.extend(headers.map(|text| after(1, text.as_bytes())));
    let shares = vectors("identity-key-sharing");
    let shares = strings(&shares, "shares", "share");
    identity.extend(shares.map(|share| after(2, &unhex(share))));
    let openers = vectors("identity-openers");
    let shares = openers["shares"].as_object().expect("shares").values();
    let shares = shares.filter_map(Value::as_str);
    identity.extend(shares.map(|share| after(3, &unhex(share))));
    let lists = strings(&openers, "sign_ins", "openers");
    let lists = lists.filter_map(|list| payload(&unhex(list)));
    identity.extend(lists.map(|list| after(4, &list[1..])));
    let approval = vectors("identity-approval");
    let codes = strings(&approval, "exchanges", "code");
    identity.extend(codes.map(|code| after(5, code.as_bytes())));
    let earlier = vectors("identity-earlier-backups");
    let earlier = strings(&earlier, "cases", "sealed");
    identity.extend(earlier.map(|sealed| after(6, &unhex(sealed))));
    write("identity", identity);
    // The code inside its light border, at three pixels to a module.
    let modules = ws_qr::draw(&"WS1N".repeat(33)).expect("a code");
    let mut code = vec![0u8; 49 * 49 / 8 + 1];
    for (at, _) in modules.iter().enumerate().filter(|(_, dark)| **dark) {
        let at = (at / ws_qr::SIDE + 4) * 49 + at % ws_qr::SIDE + 4;
        code[at / 8] |= 1 << (at % 8);
    }
    write("qr", vec![[&[49, 2][..], &code].concat()]);
    let mut directory = of(&[48, 49, 50, 51]);
    // The answers once more, as a device stores one that names a revocation.
    let answers = vectors("directory");
    let answers = strings(&answers, "key_standings", "envelope");
    directory.extend(answers.map(|answer| [b"wsev\x03", &unhex(answer)[..]].concat()));
    let export = vectors("identity-export");
    let export = unhex(export["sealed_export"].as_str().expect("an export"));
    let mut header = export.windows(6);
    let header = header.position(|bytes| bytes == b"wssp\x01\x16");
    directory.push(payload(&export[header.expect("a header")..]).expect("an envelope"));
    directory.push(export);
    write("directory", directory);
    let mut backup = of(&[25, 26]);
    let contents = vectors("messaging-backup-contents");
    let parts = strings(&contents, "part_plaintexts", "plaintext");
    backup.extend(parts.map(|part| after(0, &unhex(part))));
    let indexes = strings(&contents, "sealed_indexes", "sealed");
    backup.extend(indexes.map(|index| after(1, &unhex(index))));
    // A plaintext ends before the opening key of 32 bytes.
    let messages = vectors("messaging");
    let messages = strings(&messages, "messages", "application_data").map(unhex);
    let messages = messages.filter_map(|data| Some(after(2, data.split_last_chunk::<32>()?.0)));
    backup.extend(messages);
    write("backup", backup);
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
    // A stream as the encoder answers it, and the file around it.
    let mut streams = files("ws-imaging/tests/fixtures", &["obu"]);
    let file = ws_fuzz::picture().avif(&streams[0]).expect("a stream");
    streams.push(file.bytes);
    write("avif", streams);
    write("mls", Scene::new().inputs());
}
