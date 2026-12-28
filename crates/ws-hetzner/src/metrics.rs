//! The provider's metrics of one server: series of samples, turned into
//! [`LoadHour`]s or an [`Error`].

use serde::Deserialize;
use time::{Duration, OffsetDateTime};

use crate::{Error, LOAD_HOURS, LoadHour};

/// The seconds of an hour.
const HOUR: f64 = 3600.0;

/// Bounds far above any server the provider sells: 1024 cores, each 100
/// percent, and 1 TB a second. A value past one is a broken answer.
const MAX_CPU_PERCENT: f64 = 102_400.0;
const MAX_BYTES_PER_SECOND: f64 = 1e12;

#[derive(Deserialize)]
struct WireAnswer {
    metrics: WireMetrics,
}

#[derive(Deserialize)]
struct WireMetrics {
    /// The seconds between two samples, which the provider may choose itself.
    step: f64,
    time_series: WireSeries,
}

/// The two series the crate reads. One the provider left out has no samples.
#[derive(Deserialize)]
struct WireSeries {
    #[serde(default)]
    cpu: WireSamples,
    #[serde(default, rename = "network.0.bandwidth.out")]
    sent: WireSamples,
}

#[derive(Default, Deserialize)]
struct WireSamples {
    /// The Unix time in seconds and the number, as text.
    values: Vec<(f64, String)>,
}

/// The hours from `from` on that have numbers, by rising time.
pub(crate) fn parse_load(body: &[u8], from: OffsetDateTime) -> Result<Vec<LoadHour>, Error> {
    let answer: WireAnswer = serde_json::from_slice(body).map_err(|_| Error::Malformed)?;
    let WireMetrics { step, time_series } = answer.metrics;
    if !(1.0..=HOUR).contains(&step) {
        return Err(Error::Malformed);
    }
    let cpu = numbers(&time_series.cpu, MAX_CPU_PERCENT)?;
    let sent = numbers(&time_series.sent, MAX_BYTES_PER_SECOND)?;
    let mut hours = Vec::new();
    for hour in 0..LOAD_HOURS {
        let start = from
            .checked_add(Duration::hours(i64::from(hour)))
            .ok_or(Error::Malformed)?;
        if let (Some(percent), Some(bytes)) = (mean(&cpu, start, step), mean(&sent, start, step)) {
            hours.push(LoadHour {
                start,
                cores: percent / 100.0,
                sent_bytes: bytes * HOUR,
            });
        }
    }
    Ok(hours)
}

/// The samples that are numbers, each with its time. `NaN` and the
/// infinities say that nothing was measured, so they are gaps; a negative
/// number, one above `max` and text that is no number are broken.
fn numbers(samples: &WireSamples, max: f64) -> Result<Vec<(f64, f64)>, Error> {
    let mut numbers = Vec::new();
    for (at, text) in &samples.values {
        let value: f64 = text.parse().map_err(|_| Error::Malformed)?;
        if !value.is_finite() {
            continue;
        }
        if !(0.0..=max).contains(&value) {
            return Err(Error::Malformed);
        }
        numbers.push((*at, value));
    }
    Ok(numbers)
}

/// The mean over the hour from `start` on, or `None` if the samples, each
/// of which stands for `step` seconds, cover less than half of it.
fn mean(numbers: &[(f64, f64)], start: OffsetDateTime, step: f64) -> Option<f64> {
    let start = start.unix_timestamp() as f64;
    let (mut sum, mut count) = (0.0, 0.0);
    for (at, value) in numbers {
        if (start..start + HOUR).contains(at) {
            sum += value;
            count += 1.0;
        }
    }
    (count * step * 2.0 >= HOUR).then(|| sum / count)
}
