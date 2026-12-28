//! The clean copy of a picked file, as the app makes, sends and deletes it.

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use ws_native::{
    CleanCopy, CopyState, close_picked, hold_picked, remove_left_copies, remove_picker_copy,
};

fn fixture(name: &str) -> String {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../ws-video/tests/fixtures/");
    format!("{folder}{name}")
}

/// An empty folder of the test `name`.
fn folder(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("ws-native-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    folder
}

fn names(folder: &Path) -> Vec<String> {
    let entries = fs::read_dir(folder).unwrap();
    let mut names: Vec<_> = entries
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[track_caller]
fn until<T>(what: impl Fn() -> Option<T>) -> T {
    let begun = Instant::now();
    loop {
        if let Some(it) = what() {
            return it;
        }
        assert!(begun.elapsed() < Duration::from_secs(10), "it never came");
        thread::sleep(Duration::from_millis(5));
    }
}

fn ended(copy: &CleanCopy) -> CopyState {
    until(|| {
        let state = copy.state();
        (state.video.is_some() || state.sound.is_some() || state.refused.is_some()).then_some(state)
    })
}

#[test]
fn a_copy_lies_in_its_folder_until_it_is_removed_and_reads_as_it_was_written() {
    let folder = folder("copy");
    let source = fixture("with_udta.mp4");
    let before = fs::read(&source).unwrap();
    let copy = CleanCopy::start(&source, folder.to_str().unwrap(), Some(600)).unwrap();
    let state = ended(&copy);
    let video = state.video.unwrap();
    assert_eq!(
        (video.width, video.height, video.has_sound),
        (320, 240, true)
    );
    assert_eq!(video.file.duration_millis / 100, 10);
    assert!((state.share - 1.0).abs() < f64::EPSILON);

    let bytes = fs::read(copy.path()).unwrap();
    assert_eq!(ws_ffi::content_id_text(&bytes), video.file.content_id_text);
    assert_eq!(bytes.len() as u64, video.file.size);
    let all = u32::try_from(bytes.len()).unwrap();
    assert_eq!(copy.read(0, all), Some(bytes.clone()));
    assert_eq!(copy.read(700, 900).as_deref(), bytes.get(700..1600));
    assert_eq!(copy.read(1, all), None);

    // A byte that is another one now, in a file as long as before.
    let mut other = bytes;
    other[1000] ^= 1;
    fs::write(copy.path(), other).unwrap();
    assert_eq!(copy.read(700, 900), None);

    copy.remove();
    assert_eq!(names(&folder), [""; 0]);
    assert_eq!(copy.read(0, 1), None);
    assert_eq!(fs::read(&source).unwrap(), before);
}

#[test]
fn a_refused_copy_and_one_that_nobody_wants_any_more_leave_nothing() {
    let folder = folder("refused");
    let to = folder.to_str().unwrap();
    let sound = CleanCopy::start(&fixture("sound.m4a"), to, None).unwrap();
    assert!(ended(&sound).sound.is_some());
    drop(sound);
    assert_eq!(names(&folder), [""; 0]);

    for (source, code) in [
        ("sound.m4a", "no_video_track"),
        ("make_fixtures.sh", "no_video_track"),
        ("nothing", "unreadable"),
    ] {
        let copy = CleanCopy::start(&fixture(source), to, Some(600)).unwrap();
        assert_eq!(ended(&copy).refused.as_deref(), Some(code));
        assert_eq!(names(&folder), [""; 0]);
    }
    let long = CleanCopy::start(&fixture("good.mp4"), to, Some(600)).unwrap();
    long.remove();
    ended(&long);
    assert_eq!(names(&folder), [""; 0]);
}

#[test]
fn a_file_that_was_picked_open_is_copied_until_it_is_closed() {
    let folder = folder("picked");
    let to = folder.to_str().unwrap();
    let source = hold_picked(File::open(fixture("sound.m4a")).unwrap());
    // One look for a video and one for a sound.
    let video = CleanCopy::start(&source, to, Some(600)).unwrap();
    assert_eq!(ended(&video).refused.as_deref(), Some("no_video_track"));
    let sound = CleanCopy::start(&source, to, None).unwrap();
    close_picked(&source);
    assert!(ended(&sound).sound.is_some());
    let closed = CleanCopy::start(&source, to, None).unwrap();
    assert_eq!(ended(&closed).refused.as_deref(), Some("unreadable"));
}

#[test]
fn only_the_copies_of_an_earlier_run_go() {
    let folder = folder("left");
    let to = folder.to_str().unwrap();
    let copy = CleanCopy::start(&fixture("good.mp4"), to, Some(600)).unwrap();
    ended(&copy);
    let left = |number: u32| format!("{number:032x}.mp4");
    let others = ["IMG_0001.mp4", "abc.mp4", "notes.txt"].map(str::to_owned);
    for name in others.iter().cloned().chain((0..9).map(left)) {
        fs::write(folder.join(name), b"bytes").unwrap();
    }
    remove_left_copies(to).unwrap();
    let mut stay = others.to_vec();
    stay.push(copy.path().rsplit_once('/').unwrap().1.to_owned());
    stay.sort();
    assert_eq!(names(&folder), stay);

    // One that cannot go, in the middle of the others.
    for number in 0..9 {
        let path = folder.join(left(number));
        if number == 4 {
            fs::create_dir(path).unwrap();
        } else {
            fs::write(path, b"bytes").unwrap();
        }
    }
    assert!(remove_left_copies(to).is_err());
    stay.push(left(4));
    stay.sort();
    assert_eq!(names(&folder), stay);
}

#[test]
fn only_what_lies_in_the_folder_of_a_picker_goes() {
    let root = folder("picker");
    let ours = root.join("ImagePicker");
    let theirs = root.join("ImagePickerOwn");
    fs::create_dir_all(&ours).unwrap();
    fs::create_dir_all(&theirs).unwrap();
    let video = theirs.join("video.mov");
    fs::write(&video, b"the only one").unwrap();
    std::os::unix::fs::symlink(&video, ours.join("link.mov")).unwrap();
    let folders = [ours.to_str().unwrap().to_owned()];
    for path in [
        video.clone(),
        ours.join("../ImagePickerOwn/video.mov"),
        ours.join("link.mov"),
    ] {
        remove_picker_copy(path.to_str().unwrap(), &folders);
        assert!(video.exists());
    }
    let copy = ours.join("copy.mov");
    fs::write(&copy, b"a copy").unwrap();
    remove_picker_copy(copy.to_str().unwrap(), &folders);
    assert!(!copy.exists());
}
