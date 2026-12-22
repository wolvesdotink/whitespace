//! An MP4 as a tree of boxes, so a test can edit one box and write the file
//! again with the sizes and the chunk offsets corrected.

#![allow(dead_code, reason = "no test binary uses every helper")]

use std::ops::Range;

use ws_video::{POST_MAX_DURATION_SECS, Refusal, VideoDesc, VideoInput, clean_copy};

pub fn fixture(name: &str) -> Vec<u8> {
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// The clean copy of a file, and what `clean_copy` says of it.
pub fn copied(input: &(impl VideoInput + ?Sized)) -> Result<(Vec<u8>, VideoDesc), Refusal> {
    let mut copy = Vec::new();
    clean_copy(input, POST_MAX_DURATION_SECS, &mut copy).map(|desc| (copy, desc))
}

/// The clean copy of the file `data` after `edit`.
pub fn clean(data: &[u8], edit: impl FnOnce(&mut Node)) -> Vec<u8> {
    copied(&edited(data, edit)).unwrap().0
}

/// The bytes of each sample of the track `trak`.
pub fn samples(data: &[u8], trak: &str) -> Vec<Vec<u8>> {
    let places = places(data, trak).into_iter();
    places.map(|place| data[place].to_vec()).collect()
}

/// Where each sample of the track `trak` lies, found through its tables.
pub fn places(data: &[u8], trak: &str) -> Vec<Range<usize>> {
    let mut file = Node::file(data);
    let mut table = |kind: &str| -> Vec<u32> {
        let table = &file.at(&format!("{trak}/{kind}")).data;
        (4..table.len())
            .step_by(4)
            .map(|at| word(table, at))
            .collect()
    };
    let (runs, offsets) = (table("stsc"), table("stco"));
    let mut sizes = table("stsz").into_iter().skip(2);
    let mut places = Vec::new();
    for (number, offset) in (1..).zip(&offsets[1..]) {
        let run = runs[1..].chunks(3).rfind(|run| run[0] <= number).unwrap();
        let mut at = *offset as usize;
        for size in sizes.by_ref().take(run[1] as usize) {
            places.push(at..at + size as usize);
            at += size as usize;
        }
    }
    places
}

/// The file `data`, which has one track, with each sample after `edit`, which
/// also gets its number from 1. The sizes and the chunk offsets follow.
pub fn resampled(data: &[u8], edit: impl Fn(usize, &[u8]) -> Vec<u8>) -> Vec<u8> {
    let places = places(data, "trak");
    let samples: Vec<_> = (1..)
        .zip(&places)
        .map(|(number, place)| edit(number, &data[place.clone()]))
        .collect();
    edited(data, |file| {
        let mut at = file.mdat_start();
        let old = file.at("stco").data.clone();
        for (place, new) in places.iter().zip(&samples) {
            for chunk in (8..old.len()).step_by(4) {
                if word(&old, chunk) as usize == place.start {
                    file.at("stco").put(chunk, at as u32);
                }
            }
            at += new.len();
        }
        let sizes = samples.iter().map(|sample| sample.len() as u32);
        let sizes: Vec<_> = [0, 0, samples.len() as u32]
            .into_iter()
            .chain(sizes)
            .collect();
        file.at("stsz").data = words(&sizes);
        file.at("mdat").data = samples.concat();
    })
}

/// A unit with its length before it.
pub fn unit(bytes: &[u8]) -> Vec<u8> {
    [&(bytes.len() as u32).to_be_bytes(), bytes].concat()
}

/// A unit of these bytes, with its length before it and emulation prevention
/// bytes in it.
pub fn escaped(bytes: &[u8]) -> Vec<u8> {
    let mut nal = Vec::new();
    for byte in bytes {
        if *byte <= 3 && nal.ends_with(&[0, 0]) {
            nal.push(3);
        }
        nal.push(*byte);
    }
    unit(&nal)
}

/// An SEI unit with payloads of these types.
pub fn sei(payloads: &[(usize, &[u8])]) -> Vec<u8> {
    let number = |n: usize| [vec![0xFF; n / 255], vec![(n % 255) as u8]].concat();
    let mut bytes = vec![6];
    for (kind, payload) in payloads {
        bytes.extend([number(*kind), number(payload.len()), payload.to_vec()].concat());
    }
    bytes.push(0x80);
    escaped(&bytes)
}

/// The units of a sample with four bytes of length, each with its length.
pub fn units(mut sample: &[u8]) -> Vec<&[u8]> {
    let mut units = Vec::new();
    while !sample.is_empty() {
        let (unit, rest) = sample.split_at(4 + word(sample, 0) as usize);
        units.push(unit);
        sample = rest;
    }
    units
}

/// Makes each slice of these video samples, numbered from 1, one of an
/// instantaneous refresh picture. A sample must hold one unit.
pub fn refresh(data: &mut [u8], numbers: &[usize]) {
    let places = places(data, "trak");
    for number in numbers {
        data[places[number - 1].start + 4] = 0x65;
    }
}

/// A box: the fields before its children (all of a leaf), then the children.
#[derive(Clone, PartialEq)]
pub struct Node {
    pub kind: [u8; 4],
    pub data: Vec<u8>,
    pub kids: Vec<Node>,
}

pub fn leaf(kind: &[u8; 4], data: &[u8]) -> Node {
    Node {
        kind: *kind,
        data: data.to_vec(),
        kids: Vec::new(),
    }
}

pub fn words(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_be_bytes()).collect()
}

pub fn word(data: &[u8], at: usize) -> u32 {
    u32::from_be_bytes(data[at..at + 4].try_into().unwrap())
}

fn parse(mut data: &[u8]) -> Vec<Node> {
    let mut nodes = Vec::new();
    while !data.is_empty() {
        let (this, rest) = data.split_at(word(data, 0) as usize);
        let (kind, body) = (this[4..8].try_into().unwrap(), &this[8..]);
        let fields = match &kind {
            b"moov" | b"trak" | b"edts" | b"mdia" | b"minf" | b"dinf" | b"stbl" | b"wave"
            | b"moof" | b"traf" | b"mvex" => 0,
            b"stsd" | b"dref" => 8,
            b"avc1" => 78,
            b"mp4a" => 28 + 16 * usize::from(body[9]),
            _ => body.len(),
        };
        nodes.push(Node {
            kind,
            data: body[..fields].to_vec(),
            kids: parse(&body[fields..]),
        });
        data = rest;
    }
    nodes
}

impl Node {
    /// The whole file, as a box whose own header is not written.
    pub fn file(data: &[u8]) -> Self {
        Node {
            kids: parse(data),
            ..leaf(b"file", &[])
        }
    }

    /// The box at `path`, or this one if it is empty: at each step the first box of that type anywhere
    /// below, or the one with the index after `:`, as in `trak:1/stsd/esds`.
    pub fn at(&mut self, path: &str) -> &mut Node {
        path.split_terminator('/').fold(self, |node, step| {
            let (kind, index) = step.split_once(':').unwrap_or((step, "0"));
            let mut skip = index.parse().unwrap();
            node.find(kind.as_bytes(), &mut skip)
                .unwrap_or_else(|| panic!("no box {step} of {path}"))
        })
    }

    fn find(&mut self, kind: &[u8], skip: &mut usize) -> Option<&mut Node> {
        for kid in &mut self.kids {
            if kid.kind == kind {
                if *skip == 0 {
                    return Some(kid);
                }
                *skip -= 1;
            } else if let Some(found) = kid.find(kind, skip) {
                return Some(found);
            }
        }
        None
    }

    pub fn put(&mut self, at: usize, value: u32) {
        self.data[at..at + 4].copy_from_slice(&value.to_be_bytes());
    }

    pub fn remove(&mut self, kind: &[u8; 4]) {
        let at = self.kids.iter().position(|kid| kid.kind == *kind);
        self.kids.remove(at.unwrap());
    }

    /// Puts a second copy of the child `kind` after the last child.
    pub fn repeat(&mut self, kind: &[u8; 4]) {
        let copy = self.at(std::str::from_utf8(kind).unwrap()).clone();
        self.kids.push(copy);
    }

    fn len(&self) -> usize {
        8 + self.data.len() + self.kids.iter().map(Node::len).sum::<usize>()
    }

    fn write(&self, out: &mut Vec<u8>) {
        out.extend((self.len() as u32).to_be_bytes());
        out.extend(self.kind);
        out.extend(&self.data);
        self.kids.iter().for_each(|kid| kid.write(out));
    }

    /// Where the payload of `mdat` starts in the written file.
    pub fn mdat_start(&self) -> usize {
        let before = self.kids.iter().take_while(|kid| kid.kind != *b"mdat");
        8 + before.map(Node::len).sum::<usize>()
    }

    fn shift_chunks(&mut self, by: u32) {
        let width = match &self.kind {
            b"stco" => 4,
            b"co64" => 8,
            _ => return self.kids.iter_mut().for_each(|kid| kid.shift_chunks(by)),
        };
        for at in (8..self.data.len() / width * width).step_by(width) {
            let low = at + width - 4;
            self.put(low, word(&self.data, low).wrapping_add(by));
        }
    }
}

/// The file `data` after `edit`, its chunk offsets moved with `mdat`.
pub fn edited(data: &[u8], edit: impl FnOnce(&mut Node)) -> Vec<u8> {
    let mut file = Node::file(data);
    let old = file.mdat_start();
    edit(&mut file);
    file.shift_chunks(file.mdat_start().wrapping_sub(old) as u32);
    let mut out = Vec::new();
    file.kids.iter().for_each(|kid| kid.write(&mut out));
    out
}

/// The fields of the sequence parameter set of a 320x240 picture in High
/// profile, up to its last bit: `u` marks an Exp-Golomb number, the rest are
/// bits. Set id; chroma format, two bit depths, bypass, scaling lists; frame
/// number, picture order type and length, references, gaps; width and height
/// in blocks less 1, progressive, direct inference, cropping; the end.
const SPS: &str = "u0 u1 u0 u0 0 0 u0 u0 u2 u4 0 u19 u14 1 1 0 01";

/// That parameter set as a NAL unit, with the fields `from` written as `to`.
pub fn sps(profile: [u8; 3], from: &str, to: &str) -> Vec<u8> {
    assert!(SPS.contains(from), "no {from} in {SPS}");
    let mut bits = String::new();
    for field in SPS.replacen(from, to, 1).split(' ') {
        bits += &field.strip_prefix('u').map_or(field.into(), |number| {
            let code = format!("{:b}", number.parse::<u32>().unwrap() + 1);
            "0".repeat(code.len() - 1) + &code
        });
    }
    let mut nal = [&[0x67], &profile[..]].concat();
    for byte in bits.as_bytes().chunks(8) {
        nal.push(byte.iter().fold(0, |byte, bit| byte << 1 | (bit & 1)) << (8 - byte.len()));
    }
    escaped(&nal)[4..].to_vec()
}

/// An `avcC` body with these parameter sets, for `profile`.
pub fn avcc(profile: [u8; 3], sets: &[Vec<u8>]) -> Vec<u8> {
    let mut out = [&[1], &profile[..], &[0xFF, 0xE0 | sets.len() as u8]].concat();
    for set in sets {
        out.extend((set.len() as u16).to_be_bytes());
        out.extend(set);
    }
    out.extend([1, 0, 4, 0x68, 0xEB, 0xE3, 0xCB]);
    out
}
