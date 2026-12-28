//! What a camera sees of a code, and pictures without one.

use proptest::prelude::*;
use qrcodegen::{Mask, QrCode, QrCodeEcc, QrSegment, Version};
use ws_qr::{MAX_PIXELS, MAX_TEXT_LEN, SIDE, draw, read};

const WIDTH: usize = 640;
const HEIGHT: usize = 480;

/// How somebody holds the camera.
#[derive(Debug, Clone, Copy)]
struct View {
    /// The width of a module in pixels, in the middle of the code.
    module: f64,
    /// The angle of the camera around its axis, in degrees.
    turned: f64,
    /// How much closer the right and the lower edge are than the others.
    tilted: (f64, f64),
    /// The width of the blur, in modules.
    blur: f64,
    /// How much darker the left edge of the picture is than the right one.
    shade: f64,
    /// The most that a pixel is brighter or darker by chance.
    noise: f64,
}

const STRAIGHT: View = View {
    module: 6.0,
    turned: 0.0,
    tilted: (0.0, 0.0),
    blur: 0.0,
    shade: 0.0,
    noise: 0.0,
};

/// Numbers that look random, the same in every run.
struct Numbers(u64);

impl Numbers {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// From -1 to 1.
    fn part(&mut self) -> f64 {
        (self.next() % 2001) as f64 / 1000.0 - 1.0
    }
}

/// A picture of the code on a white card, on a grey ground.
fn picture(modules: &[bool], view: View) -> Vec<u8> {
    let mut numbers = Numbers(0x9e37_79b9_7f4a_7c15);
    let (sin, cos) = view.turned.to_radians().sin_cos();
    let side = SIDE as f64;
    let brightness = |x: f64, y: f64| {
        let (x, y) = (x - WIDTH as f64 / 2.0, y - HEIGHT as f64 / 2.0);
        let (x, y) = (
            (x * cos + y * sin) / view.module,
            (y * cos - x * sin) / view.module,
        );
        // A tilted plane: what is closer looks larger.
        let depth = 1.0 - (x * view.tilted.0 + y * view.tilted.1) / side;
        let (x, y) = (x / depth + side / 2.0, y / depth + side / 2.0);
        let inside = |border: f64| {
            let range = -border..side + border;
            range.contains(&x) && range.contains(&y)
        };
        if inside(0.0) && modules[y as usize * SIDE + x as usize] {
            30.0
        } else if inside(4.0) {
            230.0
        } else {
            110.0
        }
    };
    let width = (view.blur * view.module).max(0.8);
    let mut luma = Vec::with_capacity(WIDTH * HEIGHT);
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let mut sum = 0.0;
            for dy in 0..5 {
                for dx in 0..5 {
                    let at = |pixel: usize, step: i32| {
                        pixel as f64 + 0.5 + f64::from(step - 2) / 4.0 * width
                    };
                    sum += brightness(at(x, dx), at(y, dy));
                }
            }
            let light = 1.0 - view.shade * (1.0 - x as f64 / WIDTH as f64);
            luma.push((sum / 25.0 * light + view.noise * numbers.part()) as u8);
        }
    }
    luma
}

/// A text as long as an approval code.
fn text(seed: u64) -> String {
    let mut numbers = Numbers(seed);
    let hex: String = (0..8).map(|_| format!("{:016X}", numbers.next())).collect();
    format!("WS1N{hex}")
}

#[test]
fn a_code_is_read_turned_tilted_blurred_in_uneven_light_and_with_noise() {
    let mut views = Vec::new();
    for step in 0..12 {
        let turned = f64::from(step) * 30.0 + 15.0;
        // Tilted to each side in turn, as far as half again as large on one.
        let (sin, cos) = (turned * 3.0).to_radians().sin_cos();
        let tilted = (0.3 * sin, 0.3 * cos);
        views.push(View {
            turned,
            tilted,
            ..STRAIGHT
        });
    }
    let turned = 7.0;
    views.extend([3.0, 4.0, 5.0, 9.0].map(|module| View {
        module,
        turned,
        ..STRAIGHT
    }));
    views.extend([
        STRAIGHT,
        View {
            blur: 0.8,
            ..STRAIGHT
        },
        View {
            shade: 0.7,
            ..STRAIGHT
        },
        View {
            noise: 40.0,
            ..STRAIGHT
        },
        View {
            module: 4.0,
            turned: 200.0,
            tilted: (-0.15, 0.1),
            blur: 0.6,
            shade: 0.4,
            noise: 12.0,
        },
    ]);
    for (seed, view) in (1..).zip(views) {
        let text = text(seed);
        let luma = picture(&draw(&text).unwrap(), view);
        assert_eq!(read(&luma, WIDTH, HEIGHT), Some(text), "{view:?}");
    }
}

#[test]
fn a_code_is_read_with_errors_in_each_block_and_never_read_wrongly() {
    let text = text(5);
    let right = draw(&text).unwrap();
    let mut numbers = Numbers(7);
    let mut outcomes = [0; 2];
    for flipped in (0..=90).step_by(5) {
        let mut modules = right.clone();
        for _ in 0..flipped {
            let (x, y) = (
                9 + numbers.next() as usize % 23,
                9 + numbers.next() as usize % 23,
            );
            modules[y * SIDE + x] ^= true;
        }
        let read = read(&picture(&modules, STRAIGHT), WIDTH, HEIGHT);
        assert!(read.is_none() || read.as_ref() == Some(&text), "{flipped}");
        if flipped <= 15 {
            assert!(read.is_some(), "{flipped}");
        }
        outcomes[usize::from(read.is_some())] += 1;
    }
    assert!(outcomes.iter().all(|count| *count > 0), "{outcomes:?}");
}

#[test]
fn a_text_outside_of_the_shape_gives_no_code_and_every_other_comes_back() {
    let alphabet = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ $%*+-./:";
    let longest: String = alphabet.chars().cycle().take(MAX_TEXT_LEN).collect();
    for text in ["", "A", alphabet, &longest] {
        let luma = picture(&draw(text).unwrap(), STRAIGHT);
        assert_eq!(read(&luma, WIDTH, HEIGHT).as_deref(), Some(text));
    }
    assert!(draw(&(longest + "A")).is_none());
    assert!(draw("a").is_none());
}

#[test]
fn a_code_of_another_shape_of_the_same_size_is_none() {
    let read_of = |segments: &[QrSegment], level, mask| {
        let version = Version::new(6);
        let mask = Some(Mask::new(mask));
        let code = QrCode::encode_segments_advanced(segments, level, version, version, mask, false)
            .unwrap();
        let side = 0..code.size();
        let modules: Vec<bool> = side
            .clone()
            .flat_map(|y| side.clone().map(move |x| (x, y)))
            .map(|(x, y)| code.get_module(x, y))
            .collect();
        read(&picture(&modules, STRAIGHT), WIDTH, HEIGHT)
    };
    // Short enough to lie where it would in a code of our shape. The end of a
    // longer one lies elsewhere, so that a wrong text would come out.
    let text = "A VALID CODE";
    let one = [QrSegment::make_alphanumeric(text)];
    let two = [&one[..], &[QrSegment::make_numeric("1234")]].concat();
    for mask in 0..2 {
        let right = read_of(&one, QrCodeEcc::Medium, mask);
        assert_eq!(right.as_deref(), Some(text), "{mask}");
        for level in [QrCodeEcc::Low, QrCodeEcc::Quartile, QrCodeEcc::High] {
            assert_eq!(read_of(&one, level, mask), None, "{level:?} {mask}");
        }
        assert_eq!(read_of(&two, QrCodeEcc::Medium, mask), None, "{mask}");
    }
}

#[test]
fn a_picture_of_another_size_than_it_says_or_of_nothing_holds_no_code() {
    let luma = picture(&draw("A").unwrap(), STRAIGHT);
    assert_eq!(read(&luma, WIDTH, HEIGHT + 1), None);
    assert_eq!(read(&luma, usize::MAX, usize::MAX), None);
    assert_eq!(read(&[], 0, 0), None);
    assert_eq!(read(&[], usize::MAX, 0), None);
    assert_eq!(read(&vec![255; MAX_PIXELS + 1], MAX_PIXELS + 1, 1), None);
}

proptest! {
    #[test]
    fn no_picture_panics(luma in prop::collection::vec(any::<u8>(), 0..4000), width in 1usize..130) {
        let height = luma.len() / width;
        read(&luma[..width * height], width, height);
    }
}
