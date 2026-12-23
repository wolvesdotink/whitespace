//! Plays more and more people at once, until the hub is too slow.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use sqlx::PgPool;
use tokio::process::Command;
use tokio::task::JoinSet;
use tokio::time::{Instant, sleep, sleep_until};

use crate::Fault;
use crate::hub::{Heard, Hub};
use crate::person::{Act, MIX, Person, World, rehearse};

/// Plays each number of `people` in turn, for `length` after half a minute
/// to settle, and prints a table for each. It ends early once the 95th of a
/// hundred reads, or of the pages of the feed or of Explore, takes more than
/// half a second, or one request in a hundred fails.
///
/// Meanwhile it runs each command of `beside` with the seconds as `$1`, and
/// prints what they say: `server.sh` tells what a server does.
///
/// # Errors
///
/// If `fill` did not fill the hub, or the hub refuses one of the acts when a
/// few people try each before the first table, if `people` does not grow, or
/// if a command does not start.
pub async fn run(
    pool: &PgPool,
    hub: &Arc<Hub>,
    people: &[u32],
    length: Duration,
    beside: &[&str],
) -> Result<(), Fault> {
    if !people.is_sorted_by(|fewer, more| fewer < more) {
        return Err("each number of people must be larger than the one before".into());
    }
    let world = Arc::new(rehearse(pool, hub).await?);
    // Dropped at the end, which ends the people.
    let mut playing = JoinSet::new();
    for &number in people {
        for index in (0..number).skip(playing.len()) {
            // Popular accounts come first, so spread the people out.
            let index = u64::from(index) * 7919 % u64::from(world.accounts);
            let person = Person::of(hub, &world, u32::try_from(index)?);
            playing.spawn(stay(person, index % 10 == 0, Arc::clone(&world)));
        }
        sleep(length.min(Duration::from_secs(30))).await;
        hub.take_heard();
        let start = |command: &&str| {
            let mut shell = Command::new("sh");
            shell.args(["-c", command, "sh", &length.as_secs().to_string()]);
            shell.stdout(std::process::Stdio::piped()).spawn()
        };
        let beside: Result<Vec<_>, _> = beside.iter().map(start).collect();
        sleep(length).await;
        let (table, too_slow) = table(hub.take_heard(), length);
        println!("\n## {number} people\n\n{table}");
        for command in beside? {
            let said = command.wait_with_output().await?;
            println!("{}", String::from_utf8_lossy(&said.stdout));
            if !said.status.success() {
                println!("A command beside the people failed: {}", said.status);
            }
        }
        if too_slow {
            println!("Too slow with {number} people.");
            break;
        }
    }
    Ok(())
}

/// Does what [`MIX`] says, each act at random times of its own. A person who
/// waits for an answer does nothing else, as with a real app.
async fn stay(mut person: Person, chats: bool, world: Arc<World>) {
    let next = |person: &mut Person, (name, an_hour, _): Act| {
        let share = if name == "messages" { 10.0 } else { 1.0 };
        let hours = -(1.0 - person.roll()).ln() / (an_hour * share);
        Instant::now() + Duration::from_secs_f64(hours * 3600.0)
    };
    let acts = MIX.into_iter().filter(|act| chats || act.0 != "messages");
    let mut plan: Vec<_> = acts.map(|act| (next(&mut person, act), act)).collect();
    loop {
        plan.sort_by_key(|(due, _)| *due);
        let (due, act) = plan[0];
        sleep_until(due).await;
        // The table counts what failed.
        let _ = person.act(&world, act).await;
        plan[0].0 = next(&mut person, act);
    }
}

/// The rows whose 95th of a hundred ends the run.
const WAITED_FOR: [&str; 3] = ["**Reads**", "signed GET /posts/feed", "GET /posts/explore"];

/// The table of what was heard in `length`, and whether it was too slow.
fn table(heard: Vec<Heard>, length: Duration) -> (String, bool) {
    let mut rows: BTreeMap<&str, (Vec<Duration>, usize)> = BTreeMap::new();
    for (route, took, status) in heard {
        let failed = usize::from(!(200..300).contains(&status));
        // Files come from the disk, and the tool cannot tell if the app would
        // have held them already: they are not among the reads.
        let hub_reads = route.contains("GET /");
        let reads = hub_reads.then_some("**Reads**");
        for row in [route, "**All**"].into_iter().chain(reads) {
            let row = rows.entry(row).or_default();
            row.0.push(took);
            row.1 += failed;
        }
    }
    let mut text = "| Request | A second | Middle ms | 95th ms | 99th ms | Errors |\n\
                    | --- | ---: | ---: | ---: | ---: | ---: |\n"
        .to_owned();
    let mut too_slow = false;
    for (route, (mut times, failed)) in rows {
        times.sort();
        let [middle, slow, slowest] = [50, 95, 99].map(|part| at(&times, part).as_millis());
        let rate = times.len() as f64 / length.as_secs_f64();
        text += &format!("| {route} | {rate:.1} | {middle} | {slow} | {slowest} | {failed} |\n");
        // The many looks for messages would hide slow pages among all reads.
        too_slow |= WAITED_FOR.contains(&route) && slow > 500;
        too_slow |= route == "**All**" && failed * 100 > times.len();
    }
    (text, too_slow)
}

/// The time that `part` of a hundred of the sorted `times` do not exceed.
fn at(times: &[Duration], part: usize) -> Duration {
    let rank = (times.len() * part).div_ceil(100);
    times
        .get(rank.saturating_sub(1))
        .copied()
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A hundred reads of 1 to 100 times `step` milliseconds.
    fn reads(step: u64, status: u16) -> Vec<Heard> {
        let times = (1..=100).rev().map(|n| Duration::from_millis(n * step));
        times
            .map(|took| ("GET /posts/{post}", took, status))
            .collect()
    }

    #[test]
    fn the_table_gives_the_middle_the_95th_and_the_99th_of_a_hundred() {
        let mut heard = reads(5, 200);
        heard.push(("signed PUT /posts/{post}", Duration::ZERO, 201));
        let (table, too_slow) = table(heard, Duration::from_secs(10));
        assert!(
            table.contains("| GET /posts/{post} | 10.0 | 250 | 475 | 495 | 0 |\n"),
            "{table}"
        );
        assert!(table.contains("| **All** | 10.1 |"), "{table}");
        assert!(!too_slow);
    }

    #[test]
    fn slow_reads_and_refusals_end_the_run() {
        let length = Duration::from_secs(10);
        assert!(table(reads(6, 200), length).1, "the 95th read took 570 ms");
        // Slow pages of the feed among twenty times as many quick reads.
        let mut heard = reads(6, 200);
        heard
            .iter_mut()
            .for_each(|read| read.0 = "signed GET /posts/feed");
        heard.extend((0..20).flat_map(|_| reads(1, 200)));
        assert!(
            table(heard, length).1,
            "the 95th page of the feed took 570 ms"
        );
        let mut heard = reads(1, 200);
        heard.extend(reads(1, 429).drain(..2));
        assert!(table(heard, length).1, "two in a hundred were refused");
        // A photo may take long: it comes from the disk and the network.
        let photos = reads(6, 200).into_iter();
        let photos = photos.map(|(_, took, status)| ("GET a photo", took, status));
        assert!(!table(photos.collect(), length).1);
    }
}
