//! A picture in dark and light.

/// A point of a picture or of a code, in pixels or modules.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Point {
    pub(crate) x: f64,
    pub(crate) y: f64,
}

impl Point {
    /// This point, moved by `by` times `to`.
    pub(crate) fn plus(self, by: f64, to: Self) -> Self {
        Self {
            x: self.x + by * to.x,
            y: self.y + by * to.y,
        }
    }

    pub(crate) fn minus(self, other: Self) -> Self {
        self.plus(-1.0, other)
    }

    pub(crate) fn times(self, by: f64) -> Self {
        Self {
            x: self.x * by,
            y: self.y * by,
        }
    }

    pub(crate) fn dot(self, other: Self) -> f64 {
        self.x * other.x + self.y * other.y
    }

    /// Positive if `other` lies clockwise of this, with `y` downwards.
    pub(crate) fn cross(self, other: Self) -> f64 {
        self.x * other.y - self.y * other.x
    }

    pub(crate) fn len(self) -> f64 {
        self.x.hypot(self.y)
    }
}

pub(crate) struct Image {
    width: usize,
    height: usize,
    dark: Vec<bool>,
}

impl Image {
    /// Calls a pixel dark that is a tenth darker than the mean of the square
    /// around it, an eighth of the picture wide: light falls unevenly on a
    /// screen.
    pub(crate) fn new(luma: &[u8], width: usize, height: usize) -> Option<Self> {
        let radius = width.max(height).checked_div(16)?.max(1);
        // The sum of each column over the rows in the square.
        let mut columns = vec![0u64; width];
        let mut dark = Vec::with_capacity(luma.len());
        let row = |y: usize| {
            let from = y.checked_mul(width)?;
            luma.get(from..from.checked_add(width)?)
        };
        for y in 0..radius.min(height) {
            add(&mut columns, row(y)?)?;
        }
        for y in 0..height {
            if let Some(new) = y.checked_add(radius).filter(|new| *new < height) {
                add(&mut columns, row(new)?)?;
            }
            if let Some(old) = y.checked_sub(radius).and_then(|y| y.checked_sub(1)) {
                for (column, luma) in columns.iter_mut().zip(row(old)?) {
                    *column = column.checked_sub((*luma).into())?;
                }
            }
            let rows = span(y, radius, height)?;
            let mut sum = 0u64;
            for column in columns.iter().take(radius) {
                sum = sum.checked_add(*column)?;
            }
            for (x, luma) in row(y)?.iter().enumerate() {
                let new = x.checked_add(radius).and_then(|new| columns.get(new));
                sum = sum.checked_add(new.copied().unwrap_or(0))?;
                let old = x.checked_sub(radius).and_then(|x| x.checked_sub(1));
                let old = old.and_then(|old| columns.get(old));
                sum = sum.checked_sub(old.copied().unwrap_or(0))?;
                let count = span(x, radius, width)?.checked_mul(rows)?;
                let here = u64::from(*luma).checked_mul(count)?.checked_mul(10)?;
                dark.push(here < sum.checked_mul(9)?);
            }
        }
        Some(Self {
            width,
            height,
            dark,
        })
    }

    pub(crate) fn rows(&self) -> impl Iterator<Item = (u32, &[bool])> {
        (0..self.height).map_while(|y| {
            let from = y.checked_mul(self.width)?;
            let row = self.dark.get(from..from.checked_add(self.width)?)?;
            Some((u32::try_from(y).ok()?, row))
        })
    }

    /// Whether the pixel that `at` lies in is dark. `None` outside of the
    /// picture.
    pub(crate) fn is_dark(&self, at: Point) -> Option<bool> {
        let (x, y) = (pixel(at.x)?, pixel(at.y)?);
        if x >= self.width {
            return None;
        }
        let index = y.checked_mul(self.width)?.checked_add(x)?;
        self.dark.get(index).copied()
    }
}

fn add(columns: &mut [u64], row: &[u8]) -> Option<()> {
    for (column, luma) in columns.iter_mut().zip(row) {
        *column = column.checked_add((*luma).into())?;
    }
    Some(())
}

/// How many of `len` lines lie within `radius` of line `at`.
fn span(at: usize, radius: usize, len: usize) -> Option<u64> {
    let end = at.checked_add(radius)?.checked_add(1)?.min(len);
    u64::try_from(end.checked_sub(at.saturating_sub(radius))?).ok()
}

fn pixel(at: f64) -> Option<usize> {
    if !(0.0..4_194_304.0).contains(&at) {
        return None;
    }
    #[cfg_attr(
        not(test),
        expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "the range is checked, and a NaN is in no range"
        )
    )]
    let index = at as usize;
    Some(index)
}
