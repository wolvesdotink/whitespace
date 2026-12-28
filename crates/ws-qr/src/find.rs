//! Finds the squares in three corners of a code, and lays its grid over the
//! picture.

use crate::{
    SIDE,
    image::{Image, Point},
    modules::Modules,
};

/// The modules between the centres of two corner squares.
const LEG: f64 = SIDE as f64 - 7.0;

/// The most corner squares that a picture gives, and of these the ones seen in
/// most rows that are tried with each other.
const MAX_SEEN: usize = 64;
const MAX_TRIED: usize = 16;

/// The most ways to put three squares together that are read.
const MAX_GRIDS: usize = 6;

/// How far the small square near the fourth corner is looked for, in modules,
/// from where it would be without a tilt.
const REACH: f64 = 9.0;

/// A corner square: seven modules wide, dark, light, three dark, light, dark.
#[derive(Debug, Clone, Copy)]
struct Corner {
    center: Point,
    /// The width of a module.
    unit: f64,
    /// In how many rows it was seen.
    rows: u32,
}

/// Every code that may be in `image`, the likeliest first.
pub(crate) fn codes(image: &Image) -> impl Iterator<Item = Modules> {
    let mut corners = corners(image);
    corners.sort_by_key(|corner| core::cmp::Reverse(corner.rows));
    corners.truncate(MAX_TRIED);
    let mut grids = Vec::new();
    for (i, a) in corners.iter().enumerate() {
        for (j, b) in corners.iter().enumerate().skip(i).skip(1) {
            for c in corners.iter().skip(j).skip(1) {
                grids.extend(Grid::of([a, b, c]));
            }
        }
    }
    grids.sort_by(|a, b| a.doubt.total_cmp(&b.doubt));
    grids.truncate(MAX_GRIDS);
    grids.into_iter().filter_map(|grid| grid.modules(image))
}

fn corners(image: &Image) -> Vec<Corner> {
    let mut found: Vec<Corner> = Vec::new();
    for (y, row) in image.rows() {
        // The lengths of the last five stretches of one colour, and the pixels
        // up to here.
        let mut runs = [0.0; 5];
        let mut end = 0.0;
        for stretch in row.chunk_by(|a, b| a == b) {
            let len = stretch.iter().fold(0.0, |len, _| len + 1.0);
            let [_, a, b, c, d] = runs;
            runs = [a, b, c, d, len];
            end += len;
            if stretch.first() != Some(&true) {
                continue;
            }
            let Some(unit) = unit(runs) else { continue };
            let middle = Point {
                x: end - unit * 3.5,
                y: f64::from(y) + 0.5,
            };
            let Some(corner) = corner(image, middle, unit) else {
                continue;
            };
            let near = found.iter_mut().find(|seen| {
                seen.center.minus(corner.center).len() < 3.5 * seen.unit.max(corner.unit)
            });
            if let Some(seen) = near {
                seen.rows = seen.rows.saturating_add(1);
            } else if found.len() < MAX_SEEN {
                found.push(corner);
            }
        }
    }
    found
}

/// The width of a module if five stretches of dark and light are those of a
/// corner square.
fn unit(runs: [f64; 5]) -> Option<f64> {
    let unit = runs.iter().fold(0.0, |all, run| all + run) / 7.0;
    let fits = runs
        .iter()
        .zip([1.0, 1.0, 3.0, 1.0, 1.0])
        .all(|(run, modules)| (run - modules * unit).abs() < 0.5 * unit + 0.8);
    (unit >= 1.0 && fits).then_some(unit)
}

/// The corner square around `start`. Every line through its centre crosses it
/// in the same proportions, however it is turned, and the longest one is longer
/// by the root of two, a tilt aside. Modules of more than twice `unit` belong to
/// something else, so that the work does not grow from round to round.
fn corner(image: &Image, start: Point, unit: f64) -> Option<Corner> {
    const RIGHT: Point = Point { x: 1.0, y: 0.0 };
    const DOWN: Point = Point { x: 0.0, y: 1.0 };
    let mut center = start;
    let mut width = unit;
    // Each round comes closer to the centre of a square that is turned.
    for direction in [DOWN, RIGHT, DOWN, RIGHT, DOWN] {
        (center, width) = across(image, center, direction, width)?;
        if width > 2.0 * unit {
            return None;
        }
    }
    for direction in [Point { x: 1.0, y: 1.0 }, Point { x: 1.0, y: -1.0 }] {
        across(image, center, direction, width)?;
    }
    let (_, other) = across(image, center, RIGHT, width)?;
    Some(Corner {
        center,
        unit: (width + other) / 2.0,
        rows: 1,
    })
}

/// Crosses a corner square through `from`, and gives the middle of the way and
/// the width of a module along it, in steps of `direction`.
fn across(image: &Image, from: Point, direction: Point, unit: f64) -> Option<(Point, f64)> {
    let ([a, b, c], [d, e, f]) = (
        arm(image, from, direction, unit)?,
        arm(image, from.minus(direction), direction.times(-1.0), unit)?,
    );
    let width = self::unit([f, e, a + d, b, c])?;
    // The mean of the middles of the inner square, the light ring and the
    // whole, so that one ragged edge moves it little.
    let shift = ((a - d) * 3.0 + (b - e) * 2.0 + (c - f)) / 6.0 - 0.5;
    Some((from.plus(shift, direction), width))
}

/// How many steps from `from` are dark, then light, then dark. `None` if one
/// of them does not end after a while.
fn arm(image: &Image, from: Point, step: Point, unit: f64) -> Option<[f64; 3]> {
    let most = 4.0 * unit + 2.0;
    let mut at = from;
    let mut next = |dark: bool| {
        let mut len = 0.0;
        while image.is_dark(at) == Some(dark) {
            len += 1.0;
            at = at.plus(1.0, step);
            if len > most {
                return None;
            }
        }
        (len > 0.0).then_some(len)
    };
    Some([next(true)?, next(false)?, next(true)?])
}

/// Three corner squares that may belong to one code.
struct Grid {
    top_left: Point,
    top_right: Point,
    bottom_left: Point,
    /// How far they are from the corners of a square with modules of the size
    /// seen in them.
    doubt: f64,
}

impl Grid {
    fn of([a, b, c]: [&Corner; 3]) -> Option<Self> {
        // The longest side lies opposite the top left corner.
        let opposite = |x: &Corner, y: &Corner| x.center.minus(y.center).len();
        let sides = [
            (opposite(b, c), a, b, c),
            (opposite(a, c), b, a, c),
            (opposite(a, b), c, a, b),
        ];
        let (_, corner, x, y) = sides.into_iter().max_by(|a, b| a.0.total_cmp(&b.0))?;
        let (to_x, to_y) = (x.center.minus(corner.center), y.center.minus(corner.center));
        let (long, short) = (to_x.len().max(to_y.len()), to_x.len().min(to_y.len()));
        let units = [corner.unit, x.unit, y.unit];
        let largest = units.into_iter().fold(0.0, f64::max);
        let smallest = units.into_iter().fold(f64::INFINITY, f64::min);
        // A line that is turned by 45 degrees crosses a square on a way that
        // is longer by the root of two.
        let expected = LEG * (largest + smallest) / 2.0;
        let mean = (long + short) / 2.0;
        let slant = (to_x.dot(to_y) / (long * short)).abs();
        let fits = long < 2.0 * short
            && largest < 2.0 * smallest
            && mean < 1.6 * expected
            && expected < 1.8 * mean
            && slant < 0.6;
        let (top_right, bottom_left) = if to_x.cross(to_y) > 0.0 {
            (x.center, y.center)
        } else {
            (y.center, x.center)
        };
        fits.then_some(Self {
            top_left: corner.center,
            top_right,
            bottom_left,
            doubt: slant + (long / short - 1.0) + (largest / smallest - 1.0),
        })
    }

    /// The modules, once the fourth corner is where the timing patterns and the
    /// small square near it fit best.
    fn modules(self, image: &Image) -> Option<Modules> {
        let right = self.top_right.minus(self.top_left).times(1.0 / LEG);
        let down = self.bottom_left.minus(self.top_left).times(1.0 / LEG);
        let at = |from: Point, x: f64, y: f64| from.plus(x, right).plus(y, down);
        let without_tilt = at(self.top_left, 31.0, 31.0);
        let (rough, _) = self.best(
            image,
            steps(REACH, 0.5).map(|(x, y)| at(without_tilt, x, y)),
        )?;
        let (small, _) = self.best(image, steps(0.75, 0.125).map(|(x, y)| at(rough, x, y)))?;
        let to_picture = self.to_picture(small)?;
        Some(Modules::from_fn(|x, y| {
            // Five places in each module, so that one speck does not turn it.
            const PLACES: [(f64, f64); 5] =
                [(0.5, 0.5), (0.3, 0.5), (0.7, 0.5), (0.5, 0.3), (0.5, 0.7)];
            let dark = PLACES.iter().filter(|(dx, dy)| {
                let at = Point {
                    x: f64::from(x) + dx,
                    y: f64::from(y) + dy,
                };
                image.is_dark(to_picture.map(at)) == Some(true)
            });
            dark.count() >= 3
        }))
    }

    /// From the modules to the picture, if the middle of the small square lies
    /// at `small`.
    fn to_picture(&self, small: Point) -> Option<Projection> {
        let modules = [(3.5, 3.5), (37.5, 3.5), (3.5, 37.5), (34.5, 34.5)];
        Projection::between(
            modules.map(|(x, y)| Point { x, y }),
            [self.top_left, self.top_right, self.bottom_left, small],
        )
    }

    /// The middle of the `places` for the small square with which most of the
    /// pattern fits, and how much that is.
    fn best(&self, image: &Image, places: impl Iterator<Item = Point>) -> Option<(Point, usize)> {
        let mut best: Option<(Point, usize)> = None;
        let mut equal = 0.0;
        for place in places {
            let Some(to_picture) = self.to_picture(place) else {
                continue;
            };
            let fits = pattern().filter(|(x, y, dark)| {
                let middle = Point {
                    x: f64::from(*x) + 0.5,
                    y: f64::from(*y) + 0.5,
                };
                image.is_dark(to_picture.map(middle)) == Some(*dark)
            });
            let fits = fits.count();
            match best {
                Some((_, most)) if most > fits => {}
                Some((middle, most)) if most == fits => {
                    equal += 1.0;
                    best = Some((middle.plus(1.0 / equal, place.minus(middle)), most));
                }
                _ => {
                    equal = 1.0;
                    best = Some((place, fits));
                }
            }
        }
        best
    }
}

/// The modules of the timing patterns and of the small square, and whether each
/// is dark.
fn pattern() -> impl Iterator<Item = (u8, u8, bool)> {
    let timing = (8..33u8).flat_map(|i| [(i, 6, i & 1 == 0), (6, i, i & 1 == 0)]);
    let small = (0..5u8).flat_map(|y| (0..5u8).map(move |x| (x, y)));
    let small = small.map(|(x, y)| {
        let ring = x.abs_diff(2).max(y.abs_diff(2));
        (x.saturating_add(32), y.saturating_add(32), ring != 1)
    });
    timing.chain(small)
}

/// Every pair of numbers from `-reach` to `reach` in steps of `step`.
fn steps(reach: f64, step: f64) -> impl Iterator<Item = (f64, f64)> {
    let line = move || {
        core::iter::successors(Some(-reach), move |at| Some(at + step))
            .take_while(move |at| *at <= reach)
    };
    line().flat_map(move |y| line().map(move |x| (x, y)))
}

/// A projective map of the plane, as a matrix row by row.
struct Projection([f64; 9]);

impl Projection {
    /// The one that takes each of `from` to its place in `to`: top left, top
    /// right, bottom left, bottom right.
    fn between(from: [Point; 4], to: [Point; 4]) -> Option<Self> {
        let [a, b, c, d, e, f, g, h, i] = Self::of_square(from)?.0;
        let back = [
            e * i - f * h,
            c * h - b * i,
            b * f - c * e,
            f * g - d * i,
            a * i - c * g,
            c * d - a * f,
            d * h - e * g,
            b * g - a * h,
            a * e - b * d,
        ];
        let [a, b, c, d, e, f, g, h, i] = Self::of_square(to)?.0;
        let [j, k, l, m, n, o, p, q, r] = back;
        Some(Self([
            a * j + b * m + c * p,
            a * k + b * n + c * q,
            a * l + b * o + c * r,
            d * j + e * m + f * p,
            d * k + e * n + f * q,
            d * l + e * o + f * r,
            g * j + h * m + i * p,
            g * k + h * n + i * q,
            g * l + h * o + i * r,
        ]))
    }

    /// The one that takes the corners of the unit square to `to`.
    fn of_square([p00, p10, p01, p11]: [Point; 4]) -> Option<Self> {
        let across = p10.minus(p11);
        let down = p01.minus(p11);
        let bend = p00.minus(p10).plus(1.0, p11.minus(p01));
        let area = across.cross(down);
        if area.abs() < 1e-9 {
            return None;
        }
        let g = bend.cross(down) / area;
        let h = across.cross(bend) / area;
        Some(Self([
            p10.x - p00.x + g * p10.x,
            p01.x - p00.x + h * p01.x,
            p00.x,
            p10.y - p00.y + g * p10.y,
            p01.y - p00.y + h * p01.y,
            p00.y,
            g,
            h,
            1.0,
        ]))
    }

    /// Where `at` goes: nowhere, if it lies on the horizon.
    fn map(&self, at: Point) -> Point {
        let [a, b, c, d, e, f, g, h, i] = self.0;
        let depth = g * at.x + h * at.y + i;
        Point {
            x: (a * at.x + b * at.y + c) / depth,
            y: (d * at.x + e * at.y + f) / depth,
        }
    }
}
